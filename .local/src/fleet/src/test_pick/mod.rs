//! Which fast-tier test files a change can affect (plan plesa-wlak-me-through-expressive-hamster
//! P214): the judge tests/pick.sh picks a tier by and fleet-bench's hold check reads a merge's area
//! tests by, through `agent-core pick files` ([`crate::core_cli`]). The per-change state is built
//! once ([`agent_core::pick::state`]), and [`Judge::picked`] reads each test against it.
//!
//! A test is picked when it or a file it loads from beside it changed, or it names a script that
//! sources a changed .sh file (`expand`), or its text with what it loads names a changed file's
//! basename (not as a stub, a fake written by redirect, an assertion's expected text, an argument
//! or a stem, or a directory) or a directory a changed file sits under as `<dir>/` or `<dir>/*`,
//! or a script it runs as `$REPO_ROOT/<path>` (or through a helper's variable for one) names a
//! changed path in its code (its `$(dirname ...)` of itself read as its own repo directory), or a
//! test-side file it runs as `$BATS_TEST_DIRNAME/../<dir>/<file>` changed or names that directory,
//! or it names a changed fixture entry or runs a command a helper points at one, or it loads,
//! names or runs a changed helper or stub (`helpers`); a change to the shared harness picks every
//! file.
//! Each reading below says what it drops and the incident that made it.
//!
//! The judge reads a test's text as bash read it: NUL bytes dropped and trailing newlines cut, as
//! `$(cat)` does, and every ERE through libc's regcomp ([`crate::ere`]), as grep runs it.

use crate::ere::{collate, Ere, Grep, Subject};
use agent_core::pick::graph::Repo;
use agent_core::pick::state::{self, Change, Var};
use agent_core::pick::{blank, code, reads, records, uncomment};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use text::*;

mod text;

/// A line that sources a file: `. <path>`, `source <path>` or `lazy_lib <paths>` (a stub that
/// sources each on first call), after a command separator. Why: #5967 made bash agent-queue load its
/// verb libs through lazy_lib, and #6143's change to it picked no phase_close.bats (ar-10305). That
/// bash is gone (P94); a cleanup item retires the form. The source graph's own reading of it is
/// agent_core::pick::graph::sources.
const SOURCE_RE: &[u8] = b"(^|[[:space:];&|({])(\\.|source|lazy_lib)[[:space:]]";

/// The words that put a command next on a line ([`Judge::bare`]'s wrappers).
const WRAPPERS: &[&[u8]] = &[
    b"run", b"exec", b"env", b"then", b"do", b"else", b"elif", b"if", b"while", b"until",
    b"command", b"time", b"timeout", b"nohup", b"sudo", b"xargs", b"bash", b"sh", b"source", b".",
    b"eval", b"watch", b"setsid", b"nice", b"stdbuf", b"flock", b"&&", b"||", b"!",
];

/// Each fixture a shared helper points a tool at for every test, with the ERE of what reads it: a
/// test that runs the command, or uses the variable, reads the fixture without naming it.
/// sandbox.bash exports SETTINGS_REGISTRY at tests/fixtures/settings/settings.json, so #6590's key
/// removal there picked no test of the settings verbs and main went red (ar-10904). The command may sit
/// behind a path and a closing quote (`"$REPO_ROOT/.local/bin/agent-core" settings`).
const FIXTURE_READERS: &[(&[u8], &[u8])] = &[(
    b"tests/fixtures/settings/settings.json",
    b"(^|[^A-Za-z0-9._-])agent-core\"?[[:space:]]+settings([[:space:]]|$)|\\$\\{?SETTINGS_REGISTRY([^A-Za-z0-9_]|$)",
)];

/// The commands that only read a path they are handed (`reads`).
const READERS: &[&[u8]] = &[
    b"sed",
    b"grep",
    b"egrep",
    b"fgrep",
    b"rg",
    b"cat",
    b"head",
    b"tail",
    b"wc",
    b"ls",
    b"diff",
    b"cmp",
    b"stat",
    b"file",
    b"nl",
    b"shellcheck",
    b"test",
    b"[",
    b"[[",
    b"readlink",
    b"realpath",
];

/// What a judge is built from, past the repo and the change.
pub struct Config<'a> {
    /// `TEST_PICK_BASE`, the commit the change is read from; empty reads each lib whole.
    pub base: &'a [u8],
    /// `_TEST_PICK_HOT`: the fan-out past which a lib's change is followed one file out.
    pub hot: Option<i64>,
    /// `_TEST_PICK_HOP_MAX`: the largest script the one-level hop reads (ar-6686: a 28 MB binary).
    pub hop_max: u64,
    /// `TEST_PICK_HARNESS_RE`: the shared harness, a change to which picks every file.
    pub harness: &'a [u8],
    /// `_TEST_PICK_ENTRY_RE`: a tool's entry point, `.local/src/<tool>/<tool>`.
    pub entry: &'a [u8],
}

/// [`state`]'s variables by name.
struct Vars(HashMap<&'static str, Vec<u8>>);

impl Vars {
    fn of(lists: Vec<Vec<Var>>) -> Vars {
        Vars(lists.into_iter().flatten().collect())
    }

    fn get(&self, k: &str) -> &[u8] {
        self.0.get(k).map(Vec::as_slice).unwrap_or_default()
    }

    /// A non-empty variable as a compiled grep.
    fn grep(&self, k: &str) -> Option<Grep> {
        let v = self.get(k);
        (!v.is_empty()).then(|| Grep::new(v))
    }
}

/// The patterns the judge's readings compile once.
struct Res {
    fake: Ere,
    chmod: Ere,
    pointer: Ere,
    cp: Ere,
    dest: Ere,
    stub_word: Ere,
    defaults: Grep,
    side: Grep,
    source: Grep,
    /// The `$VAR/bin/<name>` path of each fake's name, by name.
    fake_paths: RefCell<HashMap<Vec<u8>, Rc<Ere>>>,
}

impl Res {
    fn new() -> Res {
        Res {
            fake: Ere::new(r#">>?[[:space:]]*"?[^[:space:]">]*/bin/[A-Za-z0-9._-]+"?"#),
            chmod: Ere::new(r"\$\{?[A-Za-z_][A-Za-z0-9_]*\}?/bin/[A-Za-z0-9._-]+"),
            pointer: Ere::new(
                r#"^[[:space:]]*(export[[:space:]]+)?([A-Za-z_][A-Za-z0-9_]*)=["']?\$\{?REPO_ROOT\}?/([A-Za-z0-9._/-]+)["']?([[:space:]]+#.*)?$"#,
            ),
            cp: Ere::new(r"(^|[;&|({])[[:space:]]*(cp|mv|ln|install)[[:space:]][^;&|]*$"),
            dest: Ere::new(r#"[[:space:]]+("[^"]*"|'[^']*'|[^[:space:]"']+)[[:space:]]*$"#),
            stub_word: Ere::new(r"(^|[[:space:];&|(])stub[[:space:]]+[^[:space:]]+"),
            defaults: Grep::new(
                br#"\$\{[A-Za-z0-9_]+:?[-=]\$\{?(REPO_ROOT|TESTS_DIR)\}?/[^"}[:space:]]+\}"#,
            ),
            side: Grep::new(br"\$\{?BATS_TEST_DIRNAME\}?/\.\./[A-Za-z0-9_-][A-Za-z0-9._/-]*"),
            source: Grep::new(SOURCE_RE),
            fake_paths: RefCell::new(HashMap::new()),
        }
    }

    /// A line without the two kinds of text whose script names are not a use:
    /// an assertion's expected text (`assert_output '... until fleet-dispatch reap closes it'`) when
    /// it runs no command, and a fake written by redirect (`printf '...' > "$SANDBOX/bin/<name>"`) or
    /// the `chmod +x` of one, which shadows <name> as `stub <name>` does: the uses of <name> before
    /// the target go, and every `$VAR/bin/<name>` path after it; a use after the target stays.
    /// agent_land/common.bash writes a fleet-dispatch fake for every test, so a fleet-dispatch change
    /// picked all 114 tests of the old agent_land_part2.bats (item ci-pr-shard-demand).
    fn unfake(&self, l: &[u8]) -> Option<Vec<u8>> {
        if assertion(l) && find(l, b"$(").is_none() && !l.contains(&b'`') {
            return None;
        }
        if find(l, b"/bin/").is_none() {
            return Some(l.to_vec());
        }
        let s = Subject::new(l);
        let chmod = || {
            let r = &l[skip_space(l, 0)..];
            r.strip_prefix(b"chmod")
                .is_some_and(|t| t.first().is_some_and(|c| blank(*c)))
                .then(|| self.chmod.find(&s, 0))
                .flatten()
        };
        let Some((a, b)) = self.fake.find(&s, 0).or_else(chmod) else {
            return Some(l.to_vec());
        };
        let t = s.bytes();
        let m = t[a..b].strip_suffix(b"\"").unwrap_or(&t[a..b]);
        let name = &m[m.iter().rposition(|c| *c == b'/').map_or(0, |i| i + 1)..];
        let re = self.fake_path(name);
        let tl = re.replace_bytes(&t[b..], b" ", true);
        Some([&unname(&t[..a], name)[..], b" ", &tl].concat())
    }

    fn fake_path(&self, name: &[u8]) -> Rc<Ere> {
        let mut m = self.fake_paths.borrow_mut();
        m.entry(name.to_vec())
            .or_insert_with(|| {
                let mut re = br#""?\$\{?[A-Za-z_][A-Za-z0-9_]*\}?/bin/"#.to_vec();
                for c in name {
                    if *c == b'.' {
                        re.push(b'\\');
                    }
                    re.push(*c);
                }
                re.extend_from_slice(b"\"?");
                Rc::new(Ere::bytes(&re))
            })
            .clone()
    }

    /// Each cp, mv, ln or install line without its last word, the place it
    /// writes to, which reads nothing of a repo directory of the same name. fleet_dispatch/
    /// common.bash copies one file into "$HOME/.config/shared-hooks/", and #4622's comment moved in
    /// .config/shared-hooks/project-name.sh picked all 39 files that load it (ar-7619). The source
    /// stays, so copying the directory itself still picks.
    fn undest(&self, text: &[u8]) -> Vec<u8> {
        let out: Vec<Vec<u8>> = lines(text)
            .map(|l| {
                if self.cp.hit(l) {
                    self.dest.replace_bytes(l, b"", false)
                } else {
                    l.to_vec()
                }
            })
            .collect();
        join(&out)
    }
}

/// A read kept by repo path.
type Cache<T> = RefCell<HashMap<Vec<u8>, T>>;

/// What every test is read against, built once a change list.
pub struct Judge {
    root: PathBuf,
    /// The change touches the shared harness or a helper it names: every test is picked.
    full: bool,
    /// The change as given, its ancestor directories' alternation (`_TEST_PICK_DIRS`).
    dirs: Option<Grep>,
    v: Vars,
    ext: HashSet<Vec<u8>>,
    own: Vec<Vec<u8>>,
    libs: HashSet<Vec<u8>>,
    calls: Vec<Vec<u8>>,
    bare: HashSet<Vec<u8>>,
    /// The changed names a path in another directory ends in, each with the directories it may sit in.
    parents: Vec<(Vec<u8>, Vec<u8>)>,
    no: HashSet<(Vec<u8>, Vec<u8>)>,
    ent: Option<Ere>,
    words: Option<Grep>,
    cond: Option<Grep>,
    paths: Option<Grep>,
    fixtures: Option<Grep>,
    /// The commands that read a changed fixture a helper points them at ([`FIXTURE_READERS`]).
    readers: Option<Grep>,
    helper: Option<Grep>,
    stub: Option<Grep>,
    hop: Option<Grep>,
    hop_lib: Option<Grep>,
    alias: Option<Grep>,
    hop_max: u64,
    res: Res,
    /// The repo files read, by path: a file many tests load is read once.
    files: Cache<Option<Rc<Vec<u8>>>>,
    /// The one-level read of each script, `None` for one not read.
    hops: Cache<Option<Rc<Vec<u8>>>>,
    /// Each shared helper's repo-file defaults (`load ../helpers/<rel>`), by rel.
    defaults: Cache<Rc<Vec<Vec<u8>>>>,
}

/// Each proper ancestor directory of the paths, regex-escaped, as one alternation, as the awk
/// that built `_TEST_PICK_DIRS` joined them.
fn ancestors(changed: &[u8]) -> Vec<u8> {
    let mut seen = HashSet::new();
    let mut o = vec![];
    for l in lines(changed) {
        let parts: Vec<&[u8]> = if l.is_empty() {
            vec![]
        } else {
            l.split(|c| *c == b'/').collect()
        };
        let Some(first) = parts.first() else { continue };
        let mut p = first.to_vec();
        for part in &parts[1..] {
            if seen.insert(p.clone()) {
                if !o.is_empty() {
                    o.push(b'|');
                }
                for c in &p {
                    if b"][\\.*^$+?(){}|".contains(c) {
                        o.push(b'\\');
                    }
                    o.push(*c);
                }
            }
            p.push(b'/');
            p.extend_from_slice(part);
        }
    }
    o
}

/// The changed bare names and verb names, one set.
fn bare_names(v: &Vars) -> HashSet<Vec<u8>> {
    let bare = [v.get("_TEST_PICK_BARE"), v.get("_TEST_PICK_VERB_NAMES")];
    if bare.concat().is_empty() {
        return HashSet::new();
    }
    lines(&bare.join(&b'\n'))
        .filter(|l| !l.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// Each changed name a path in another directory ends in, with the directories it may sit in as
/// ` <dir> ` runs, in first-seen order.
fn parents(v: &Vars) -> Vec<(Vec<u8>, Vec<u8>)> {
    let par = [
        v.get("_TEST_PICK_PARENTS"),
        v.get("_TEST_PICK_VERB_PARENTS"),
    ];
    let mut parents: Vec<(Vec<u8>, Vec<u8>)> = vec![];
    if par.concat().is_empty() {
        return parents;
    }
    for l in lines(&par.join(&b'\n')) {
        let mut f = l.split(|c| *c == b'\t');
        let (n, d) = (f.next().unwrap_or_default(), f.next().unwrap_or_default());
        let i = match parents.iter().position(|(x, _)| x == n) {
            Some(i) => i,
            None => {
                parents.push((n.to_vec(), vec![]));
                parents.len() - 1
            }
        };
        parents[i].1.extend_from_slice(&[b" ", d, b" "].concat());
    }
    parents
}

/// The verb and name pairs a verb's word does not count for.
fn verb_no(v: &Vars) -> HashSet<(Vec<u8>, Vec<u8>)> {
    lines(v.get("_TEST_PICK_VERB_NO"))
        .map(|l| {
            let mut f = l.split(|c| blank(*c)).filter(|w| !w.is_empty());
            let a = f.next().unwrap_or_default().to_vec();
            (a, f.next().unwrap_or_default().to_vec())
        })
        .collect()
}

/// The grep for a command that reads a changed fixture a helper points it at, `None` for none.
fn readers_grep(changed: &[u8]) -> Option<Grep> {
    let res: Vec<&[u8]> = FIXTURE_READERS
        .iter()
        .filter(|(f, _)| records(changed).contains(f))
        .map(|(_, re)| *re)
        .collect();
    (!res.is_empty()).then(|| Grep::new(&[b"(", &res.join(&b"|"[..])[..], b")"].concat()))
}

/// The grep for a reference to a directory a changed path sits under, `None` for no directory.
fn dirs_grep(changed: &[u8]) -> Option<Grep> {
    let dirs = ancestors(changed);
    (!dirs.is_empty()).then(|| {
        Grep::new(
            &[
                &br#"(^|[^A-Za-z0-9._/-]|(\$\{?[A-Za-z_][A-Za-z0-9_]*\}?"?|~|\.\.?|\))/)("#[..],
                &dirs,
                br#")/($|[*"'[:space:]);])"#,
            ]
            .concat(),
        )
    })
}

/// Each `.local/bin/<name>` symlink of `root` and the repo path it resolves to, as `realpath -m
/// --relative-to=<repo>` reads it: a dangling link resolves by its text.
pub fn bin_links(root: &Path) -> Vec<(Vec<u8>, Vec<u8>)> {
    let Ok(root) = std::fs::canonicalize(root) else {
        return vec![];
    };
    let Ok(dir) = std::fs::read_dir(root.join(".local/bin")) else {
        return vec![];
    };
    let mut out = vec![];
    for e in dir.flatten() {
        let (p, name) = (e.path(), e.file_name());
        if name.as_bytes().starts_with(b".") || !e.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        let target = std::fs::canonicalize(&p).or_else(|_| {
            let t = std::fs::read_link(&p)?;
            let mut r = PathBuf::new();
            for c in root.join(".local/bin").join(t).components() {
                match c {
                    std::path::Component::ParentDir => drop(r.pop()),
                    std::path::Component::CurDir => {}
                    c => r.push(c),
                }
            }
            Ok::<_, std::io::Error>(r)
        });
        if let Some(rel) = target
            .ok()
            .and_then(|t| t.strip_prefix(&root).ok().map(Path::to_path_buf))
        {
            let link = [b".local/bin/", name.as_bytes()].concat();
            out.push((link, rel.as_os_str().as_bytes().to_vec()));
        }
    }
    out.sort();
    out
}

/// The texts of `<root>/tests/helpers/*.bash`, in name order.
pub fn helper_texts(root: &Path) -> Vec<Vec<u8>> {
    let Ok(dir) = std::fs::read_dir(root.join("tests/helpers")) else {
        return vec![];
    };
    let mut files: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.as_os_str().as_bytes().ends_with(b".bash") && p.is_file())
        .collect();
    files.sort();
    files.iter().filter_map(|p| std::fs::read(p).ok()).collect()
}

impl Judge {
    /// The judge of `changed` (repo paths, one a line) in the repo at `root`, which `repo` reads.
    pub fn new(repo: &Repo, root: &Path, cfg: &Config, changed: &[u8]) -> Judge {
        let (full, lists) = Self::state(repo, root, cfg, changed);
        let v = Vars::of(lists);
        let set = |k: &str| -> HashSet<Vec<u8>> {
            lines(v.get(k))
                .filter(|l| !l.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        };
        let ent = v.get("_TEST_PICK_VERB_ENT");
        let own = lines(v.get("_TEST_PICK_OWN")).map(<[u8]>::to_vec).collect();
        let calls = lines(v.get("_TEST_PICK_CALLS"))
            .map(<[u8]>::to_vec)
            .collect();
        Judge {
            root: root.to_path_buf(),
            full,
            dirs: dirs_grep(changed),
            ext: set("_TEST_PICK_EXT"),
            own,
            libs: set("_TEST_PICK_LIBS"),
            calls,
            bare: bare_names(&v),
            parents: parents(&v),
            no: verb_no(&v),
            ent: (!ent.is_empty()).then(|| Ere::bytes(&[b"(", ent, b")"].concat())),
            words: v.grep("_TEST_PICK_WORDS"),
            cond: v.grep("_TEST_PICK_COND_WORDS"),
            paths: v
                .grep("_TEST_PICK_PATHS")
                .and(v.grep("_TEST_PICK_PATHS_RE"))
                .map(|_| {
                    Grep::new(&[b"[A-Za-z0-9._/-]*(", v.get("_TEST_PICK_PATHS_RE"), b")"].concat())
                }),
            fixtures: v.grep("_TEST_PICK_FIXTURES"),
            readers: readers_grep(changed),
            helper: v.grep("_TEST_PICK_HELPER_RE"),
            stub: v.grep("_TEST_PICK_STUB_RE"),
            hop: v.grep("_TEST_PICK_HOP"),
            hop_lib: v.grep("_TEST_PICK_HOP_LIB"),
            alias: v.grep("_TEST_PICK_ALIAS_RE"),
            hop_max: cfg.hop_max,
            v,
            res: Res::new(),
            files: RefCell::new(HashMap::new()),
            hops: RefCell::new(HashMap::new()),
            defaults: RefCell::new(HashMap::new()),
        }
    }

    /// Whether the change runs every test, and the per-change state lists the judge reads: the
    /// helpers' always, the expansion, names and aliases unless every test runs.
    fn state(repo: &Repo, root: &Path, cfg: &Config, changed: &[u8]) -> (bool, Vec<Vec<Var>>) {
        let harness = Grep::new(cfg.harness);
        let helpers = state::helpers(repo, changed, &|p: &[u8]| harness.matches(p));
        let full = harness.any(changed)
            || helpers
                .iter()
                .any(|(k, v)| *k == "_TEST_PICK_HELPER_FULL" && !v.is_empty());
        let get = |k: &str| {
            helpers
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let (stubs, callers) = (get("_TEST_PICK_STUBS"), get("_TEST_PICK_STUB_CALLERS"));
        let mut lists = vec![helpers.clone()];
        if !full {
            let joined = repo.joined();
            let entry = Ere::bytes(cfg.entry);
            let is_entry = |p: &[u8]| entry.hit(p);
            let links = || bin_links(root);
            let c = Change {
                base: cfg.base,
                hot: cfg.hot,
                entry: &is_entry,
                stubs: &stubs,
                stub_callers: &callers,
                joined: &joined,
                links: &links,
            };
            let ext = state::expand(repo, &c, changed);
            let find = |k: &str| {
                ext.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            let (e, l) = (find("_TEST_PICK_EXT"), find("_TEST_PICK_LIBS"));
            lists.push(state::names(repo, &e, &l));
            lists.push(state::aliases(&helper_texts(root)));
            lists.push(ext);
        }
        (full, lists)
    }

    fn path(&self, rel: &[u8]) -> PathBuf {
        self.root.join(OsStr::from_bytes(rel))
    }

    /// `[ -f <root>/<rel> ] && cat`: the file's text, `None` for no regular file.
    fn file(&self, rel: &[u8]) -> Option<Rc<Vec<u8>>> {
        if let Some(t) = self.files.borrow().get(rel) {
            return t.clone();
        }
        let p = self.path(rel);
        let t = p
            .is_file()
            .then(|| std::fs::read(&p).ok())
            .flatten()
            .map(Rc::new);
        self.files.borrow_mut().insert(rel.to_vec(), t.clone());
        t
    }

    fn in_ext(&self, p: &[u8]) -> bool {
        self.ext.contains(p)
    }

    /// The text calls a function the change touched.
    fn calls(&self, text: &[u8]) -> bool {
        let names: Vec<&[u8]> = self.calls.iter().map(Vec::as_slice).collect();
        !self.v.get("_TEST_PICK_CALLS").is_empty() && reads::calls(text, &names)
    }

    /// A test under tests/<tier>/<tool>/ of a tool whose own lib reached a
    /// touched name of a lib many files source.
    fn own(&self, test: &[u8]) -> bool {
        if self.v.get("_TEST_PICK_OWN").is_empty() {
            return false;
        }
        let parts: Vec<&[u8]> = test.split(|c| *c == b'/').collect();
        let tool: &[u8] = match parts.as_slice() {
            [b"tests", t, tool, _] if !t.is_empty() && !tool.is_empty() => tool,
            _ => b"",
        };
        self.own.iter().any(|o| o == tool)
    }

    /// Whether `test` (a repo path) with `text` is picked for the change.
    pub fn picked(&self, test: &[u8], text: &[u8]) -> bool {
        if self.full || self.in_ext(test) || self.own(test) {
            return true;
        }
        let orig = cat(text);
        let dir = match test.iter().rposition(|c| *c == b'/') {
            Some(i) => &test[..i],
            None => test,
        };
        let mut seen: Vec<Vec<u8>> = vec![];
        let Some(mut text) = self.loads(dir, &orig, &mut seen) else {
            return true;
        };
        let add = self.helper_defaults(&text);
        text.extend_from_slice(&add);
        let Some(side) = self.side(dir, &text, &mut seen) else {
            return true;
        };
        let mut code = uncommented(&text);
        let add = self.aliased(&code);
        code.extend_from_slice(&add);
        text.extend_from_slice(&add);
        if self.helper_hit(&code) || self.hop_hit(&code) {
            return true;
        }
        let named = if self.v.get("_TEST_PICK_LIBS").is_empty() {
            text.clone()
        } else {
            self.unpoint(&text)
        };
        if !self.v.get("_TEST_PICK_PATHS").is_empty() && self.path_named(&named) {
            return true;
        }
        if self.word_hit(&named, &orig, &seen) {
            return true;
        }
        // A fixture is data for the tests that name it, so a change under tests/fixtures/<top>
        // picks those, not the whole tier: a comms-lint fixture ran every file of both tiers (#3040).
        if self.fixtures.as_ref().is_some_and(|g| g.any(&text)) {
            return true;
        }
        if self
            .readers
            .as_ref()
            .is_some_and(|g| g.any(&code) || g.any(&self.helpers_loaded(&code)))
        {
            return true;
        }
        // A reference starts the path or follows a root: `$VAR/`, `"$VAR"/`, `${VAR}/`, `~/`,
        // `./`, `../` or `$(...)/`; after any other `/` it is a deeper directory of the same name
        // (`.local/src/docs/` is not `docs/`). After the slash comes `*`, a quote, a space, `)`, `;`
        // or the line end, so `<dir>/<file>` is a path to one file. A copy's destination is not a
        // reference (undest); nor is a comment (ar-8506).
        let Some(dirs) = &self.dirs else { return false };
        let all = [code, side].concat();
        dirs.any(&all) && dirs.any(&self.res.undest(&all))
    }

    /// The test's text with each file it loads from beside it, `None` when one of those changed.
    ///
    /// A file the test loads from beside it (`load 'fleet_dispatch/common'`) is part of its text,
    /// and a change to it picks the test; so is a file that one loads, to any depth. bats resolves
    /// `load x` against the test's own directory, as x.bash and then x. A helper (../helpers) is
    /// matched by _TEST_PICK_HELPER_RE.
    fn loads(&self, dir: &[u8], orig: &[u8], seen: &mut Vec<Vec<u8>>) -> Option<Vec<u8>> {
        let mut text = orig.to_vec();
        let mut new = text.clone();
        while !new.is_empty() {
            let mut more = vec![];
            for l in lines(&new) {
                let Some(rel) = load_arg(l) else { continue };
                if rel.starts_with(b"../") || rel.starts_with(b"/") {
                    continue;
                }
                let base = [dir, b"/", rel].concat();
                let bash = [&base[..], b".bash"].concat();
                if self.in_ext(&bash) || self.in_ext(&base) {
                    return None;
                }
                let (inc, t) = match self.file(&bash) {
                    Some(t) => (bash, t),
                    None => match self.file(&base) {
                        Some(t) => (base, t),
                        None => continue,
                    },
                };
                if seen.contains(&inc) {
                    continue;
                }
                seen.push(inc);
                more.push(b'\n');
                more.extend_from_slice(&cat(&t));
            }
            text.extend_from_slice(&more);
            new = more;
        }
        Some(text)
    }

    /// `$REPO_ROOT/<file>` lines for each repo file a shared helper the text loads reads.
    ///
    /// A shared helper that reads a repo file for the tests that load it names that file as the
    /// default of an expansion (panel.bash: TMUX_CONF="${TMUX_CONF:-$REPO_ROOT/.tmux.conf}"), so a
    /// test that loads it names the file: watch_bind.bats asserts binds only through bind_for, and
    /// #2276's .tmux.conf change was not picked and passed CI against the old bind (ar-2652). Only
    /// a default counts: sandbox.bash names every subject as a plain path.
    fn helper_defaults(&self, text: &[u8]) -> Vec<u8> {
        let mut add = vec![];
        for l in lines(text) {
            let Some(rel) = load_arg(l).and_then(|r| r.strip_prefix(b"../helpers/")) else {
                continue;
            };
            for inc in self.defaults(trim_read(rel)).iter() {
                add.extend_from_slice(b"\n$REPO_ROOT/");
                add.extend_from_slice(inc);
            }
        }
        add
    }

    /// The code of each shared helper the test loads (`load ../helpers/<rel>`), so a helper that
    /// reads `$SETTINGS_REGISTRY` counts for the tests that load it ([`FIXTURE_READERS`]).
    fn helpers_loaded(&self, code: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        for l in lines(code) {
            let Some(rel) = load_arg(l).and_then(|r| r.strip_prefix(b"../helpers/")) else {
                continue;
            };
            let rel = trim_read(rel);
            let rel = rel.strip_suffix(b".bash").unwrap_or(rel);
            if let Some(t) = self.file(&[b"tests/helpers/", rel, b".bash"].concat()) {
                out.push(b'\n');
                out.extend_from_slice(&uncommented(&t));
            }
        }
        out
    }

    /// The text of each test-side file the test runs from a sibling directory of tests/, `None`
    /// when one of them changed.
    ///
    /// A test-side file the test runs from a sibling directory of tests/ (`node --test
    /// "$BATS_TEST_DIRNAME/../agent-web/readers.test.mjs"`) picks the test when it changes, and the
    /// directories it names count as the test's (picked's last check): readers.test.mjs reads
    /// .local/src/agent-web/src/, so #3200's change there was not picked (ar-4674). Its words do
    /// not count. helpers and vendor are the harness; a fixture is data, matched in picked. A file
    /// directly in tests/ is one the test names by basename already.
    fn side(&self, dir: &[u8], text: &[u8], seen: &mut Vec<Vec<u8>>) -> Option<Vec<u8>> {
        let up: &[u8] = match dir.iter().rposition(|c| *c == b'/') {
            Some(i) => &dir[..i],
            None => b".",
        };
        let mut side = vec![];
        if find(text, b"BATS_TEST_DIRNAME").is_none() {
            return Some(side);
        }
        let mut refs: Vec<Vec<u8>> = self
            .res
            .side
            .each(text)
            .into_iter()
            // A match's first `/..` is its `/../` (no `/` comes before it in the variable).
            .filter_map(|m| find(&m, b"/..").map(|i| m[i + 4..].to_vec()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        refs.sort_by(|a, b| collate(&String::from_utf8_lossy(a), &String::from_utf8_lossy(b)));
        for rel in refs {
            if [&b"helpers/"[..], b"vendor/", b"fixtures/"]
                .iter()
                .any(|p| rel.starts_with(p))
                || rel.ends_with(b"/")
                || !rel.contains(&b'/')
            {
                continue;
            }
            let inc = [up, b"/", &rel].concat();
            if self.in_ext(&inc) {
                return None;
            }
            let Some(t) = self.file(&inc) else { continue };
            if seen.contains(&inc) {
                continue;
            }
            seen.push(inc);
            side.push(b'\n');
            side.extend_from_slice(&cat(&t));
        }
        Some(side)
    }

    /// `$REPO_ROOT/<path>` lines for each script a shared helper names by a variable the code uses.
    ///
    /// A script the shared helpers name for every test (sandbox.bash: AGENT_ASK="$REPO_ROOT/
    /// .local/bin/agent-ask") is named where the test's code uses its variable:
    /// questions_panel.bats runs agent-ask only as "$AGENT_ASK", so #2385's agent-ask change was
    /// not picked and went red on main (ar-4309).
    fn aliased(&self, code: &[u8]) -> Vec<u8> {
        let mut add = vec![];
        let Some(alias) = &self.alias else { return add };
        let used: HashSet<Vec<u8>> = alias
            .each(code)
            .iter()
            .map(|m| alias_var(m).to_vec())
            .collect();
        if used.is_empty() {
            return add;
        }
        for l in lines(self.v.get("_TEST_PICK_ALIASES")) {
            let mut f = l.split(|c| blank(*c)).filter(|w| !w.is_empty());
            let var = f.next().unwrap_or_default();
            if !used.contains(var) {
                continue;
            }
            let r = trim_read(l);
            let r = trim_read(&r[r.iter().position(|c| blank(*c)).unwrap_or(r.len())..]);
            add.extend_from_slice(b"\n$REPO_ROOT/");
            add.extend_from_slice(r);
        }
        add
    }

    /// The repo files a shared helper names as an expansion's default, a directory with a slash.
    fn defaults(&self, rel: &[u8]) -> Rc<Vec<Vec<u8>>> {
        if let Some(d) = self.defaults.borrow().get(rel) {
            return d.clone();
        }
        let mut out = vec![];
        let f = [b"tests/helpers/", rel, b".bash"].concat();
        if let Some(t) = self.file(&f) {
            for m in self.res.defaults.each(&t) {
                // ${NAME:-$REPO_ROOT/<path>} -> <path>; ${NAME:-$TESTS_DIR/<path>} -> tests/<path>.
                let i = m.iter().position(|c| *c == b'$').unwrap_or(0);
                let j = m[i + 1..]
                    .iter()
                    .position(|c| *c == b'$')
                    .map_or(m.len(), |j| i + 1 + j);
                let mut r = m[j + 1..].strip_prefix(b"{").unwrap_or(&m[j + 1..]);
                r = r.strip_suffix(b"}").unwrap_or(r);
                let p = if let Some(x) = r.strip_prefix(b"TESTS_DIR") {
                    let x = x.strip_prefix(b"}").unwrap_or(x);
                    match x.strip_prefix(b"/") {
                        Some(x) => [b"tests/", x].concat(),
                        None => r.to_vec(),
                    }
                } else if let Some(x) = r.strip_prefix(b"REPO_ROOT") {
                    let x = x.strip_prefix(b"}").unwrap_or(x);
                    x.strip_prefix(b"/")
                        .map_or_else(|| r.to_vec(), <[u8]>::to_vec)
                } else {
                    r.to_vec()
                };
                let path = self.path(&p);
                if path.is_dir() {
                    let mut d = p.strip_suffix(b"/").unwrap_or(&p).to_vec();
                    d.push(b'/');
                    out.push(d);
                } else if path.is_file() {
                    out.push(p);
                }
            }
        }
        let out = Rc::new(out);
        self.defaults.borrow_mut().insert(rel.to_vec(), out.clone());
        out
    }

    /// The test's code loads or names a changed helper, or runs, stubs or
    /// reaches through a helper function a changed stub.
    fn helper_hit(&self, code: &[u8]) -> bool {
        self.helper.as_ref().is_some_and(|g| g.any(code))
            || self.stub.as_ref().is_some_and(|g| g.any(code))
    }

    /// A repo script the test code runs by path names the change. Such a
    /// script is read one level down, for the whole repo paths its code names:
    /// worktree_create_hook.bats runs worktree-remove.sh, which runs .local/src/tmux/worktree.sh
    /// by path, so #2127's worktree.sh change was not picked and went red on main (ar-4309). Only a
    /// changed path with a directory in it counts there, never a bare name. A top-level
    /// tests/<name>.sh counts too. A narrowed lib (_TEST_PICK_HOP_LIB) counts only off a source
    /// line, and only in a script that calls a touched function.
    fn hop_hit(&self, code: &[u8]) -> bool {
        if self.hop.is_none() && self.hop_lib.is_none() {
            return false;
        }
        for r in repo_refs(code) {
            if let Some(t) = r.strip_prefix(b"tests/") {
                let top = t.len() >= 4 && t[0] != b'/' && t.ends_with(b".sh");
                if !top {
                    continue;
                }
            }
            if r.is_empty() {
                continue;
            }
            let Some(body) = self.hop_body(&r) else {
                continue;
            };
            if self.hop.as_ref().is_some_and(|g| g.any(&body)) {
                return true;
            }
            if let Some(g) = &self.hop_lib {
                if g.any(&self.res.source.without(&body))
                    && self.calls(&[&body[..], b"\n"].concat())
                {
                    return true;
                }
            }
        }
        false
    }

    /// The uncommented text of a script the hop may read: a small text file.
    /// session_send.bats names the git-ignored 28 MB agent-panel binary, and pick.sh ui spun on it
    /// for hours (ar-6686). A binary has a NUL.
    fn hop_body(&self, r: &[u8]) -> Option<Rc<Vec<u8>>> {
        if let Some(b) = self.hops.borrow().get(r) {
            return b.clone();
        }
        let p = self.path(r);
        let b = p
            .is_file()
            .then(|| std::fs::metadata(&p).ok())
            .flatten()
            .filter(|m| m.len() <= self.hop_max)
            .and_then(|_| std::fs::read(&p).ok())
            .filter(|t| !t.contains(&0) && t.iter().any(|c| *c != b'\n'))
            .map(|t| Rc::new(self.own_dir(r, &trim_nl(uncomment(&t)))));
        self.hops.borrow_mut().insert(r.to_vec(), b.clone());
        b
    }

    /// `code` of the script at `rel` with its own directory written in ([`own_dir`]): `rel`'s
    /// directory, and the repo directory its link resolves to; a script that resolves outside the
    /// repo, or sits at its top, keeps its text.
    fn own_dir(&self, rel: &[u8], code: &[u8]) -> Vec<u8> {
        let dir = |p: &[u8]| p.iter().rposition(|c| *c == b'/').map(|k| p[..k].to_vec());
        let real = std::fs::canonicalize(self.path(rel)).ok().and_then(|p| {
            let root = std::fs::canonicalize(&self.root).ok()?;
            Some(p.strip_prefix(root).ok()?.as_os_str().as_bytes().to_vec())
        });
        match (dir(rel), real.as_deref().and_then(dir)) {
            (Some(d), Some(r)) => own_dir(code, &d, &r),
            _ => code.to_vec(),
        }
    }

    /// The text without each line that only points a variable at a lib
    /// expand narrowed (_TEST_PICK_LIBS), `export PROJECT_NAME_LIB="$REPO_ROOT/<lib>"`, when no
    /// other line uses that variable: it hands the lib to the script under test, whose source line
    /// expand judged. agent_land/common.bash has that line for every agent_land test, and 37 files
    /// named project-name.sh only there (#4622, ar-7619).
    fn unpoint(&self, text: &[u8]) -> Vec<u8> {
        let ls: Vec<&[u8]> = lines(text).collect();
        let mut ptr: HashMap<usize, Vec<u8>> = HashMap::new();
        let mut used: HashSet<&[u8]> = HashSet::new();
        for (i, l) in ls.iter().enumerate() {
            if find(l, b"REPO_ROOT").is_some() {
                let s = Subject::new(l);
                if let Some(g) = self.res.pointer.find_groups(&s, 0) {
                    let at = |k: usize| {
                        g[k].map(|(a, b)| s.bytes()[a..b].to_vec())
                            .unwrap_or_default()
                    };
                    if self.libs.contains(&at(3)) {
                        ptr.insert(i, at(2));
                        continue;
                    }
                }
            }
            let mut j = 0;
            while j < l.len() {
                if l[j] != b'$' {
                    j += 1;
                    continue;
                }
                let k = if l.get(j + 1) == Some(&b'{')
                    && l.get(j + 2).is_some_and(|c| ident_start(*c))
                {
                    j + 2
                } else if l.get(j + 1).is_some_and(|c| ident_start(*c)) {
                    j + 1
                } else {
                    j += 1;
                    continue;
                };
                let mut e = k;
                while l.get(e).is_some_and(|c| code::ident(*c)) {
                    e += 1;
                }
                used.insert(&l[k..e]);
                j = e;
            }
        }
        let out: Vec<Vec<u8>> = ls
            .iter()
            .enumerate()
            .filter(|(i, _)| ptr.get(i).is_none_or(|v| used.contains(v.as_slice())))
            .map(|(_, l)| l.to_vec())
            .collect();
        trim_nl(join(&out))
    }

    /// The text names a changed shared basename as `<parent>/<name>`,
    /// other than as the tail of a longer path that is a tracked file which did not change.
    /// fleet_dispatch/common.bash reads .local/src/notes-cli/src/projects/shape.rs, so a change to
    /// hub-core's or agent-web's src/projects.rs picked every fleet_dispatch*.bats file (ar-3036).
    fn path_named(&self, text: &[u8]) -> bool {
        let Some(g) = &self.paths else { return false };
        let ends = |a: &[u8], b: &[u8]| {
            a == b || (a.len() > b.len() && a.ends_with(b) && a[a.len() - b.len() - 1] == b'/')
        };
        let ext = self.v.get("_TEST_PICK_EXT");
        let shared = self.v.get("_TEST_PICK_SHARED_FILES");
        for tok in g.each(text) {
            let tok = trim_read(&tok);
            if tok.is_empty() {
                continue;
            }
            for c in lines(ext).map(trim_read) {
                if ends(tok, c) || ends(c, tok) {
                    return true;
                }
            }
            if !lines(shared).map(trim_read).any(|f| ends(tok, f)) {
                return true;
            }
        }
        false
    }

    /// A test's text as the word reads see it: without the stubs' and fakes' own
    /// words, comments, a name in another directory or one that is text and not a run, the @test
    /// title, and each path reduced to its last part.
    fn norm(&self, x: &[u8]) -> Vec<u8> {
        let a: Vec<Vec<u8>> = lines(x)
            .map(unstub)
            .filter_map(|l| self.res.unfake(&l))
            .collect();
        let mut s = join(&a);
        if !a.is_empty() {
            s.push(b'\n');
        }
        let u = uncomment(&s);
        let out: Vec<Vec<u8>> = records(&u)
            .into_iter()
            .map(|l| {
                let l = self.otherdir(l);
                let l = self.bare(&l);
                let l = untitle(&l, b"").unwrap_or(l);
                let l = if find(&l, b"stub").is_some() {
                    self.res.stub_word.substitute_bytes(&l, b"\\1stub", true)
                } else {
                    l
                };
                to_last(&l)
            })
            .collect();
        trim_nl(join(&out))
    }

    /// The line without each changed word that ends a path in another
    /// directory: `<dir>/<word>` where <dir> is a literal name (not a variable, `.` or `..`) other
    /// than the one its changed file sits in. `mkdir -p "$HOME/.config/fleet-bench"` names a config
    /// directory, not .local/bin/fleet-bench (ar-3036); `$REPO_ROOT/.local/bin/fleet-bench` stays.
    fn otherdir(&self, line: &[u8]) -> Vec<u8> {
        let mut cur = line.to_vec();
        for (name, dirs) in &self.parents {
            if name.is_empty() {
                continue;
            }
            let needle = [b"/", &name[..]].concat();
            let mut s: &[u8] = &cur;
            let mut out = vec![];
            while let Some(j) = find(s, &needle) {
                let pre = &s[..j];
                let e = j + needle.len();
                let mut keep = true;
                if !s.get(e).is_some_and(|c| name_byte(*c)) {
                    let d0 = pre
                        .iter()
                        .rposition(|c| !file_byte(*c))
                        .map_or(0, |i| i + 1);
                    if d0 < pre.len() {
                        let dir = &pre[d0..];
                        let before = d0.checked_sub(1).map(|i| pre[i]);
                        let padded = [b" ", dir, b" "].concat();
                        if dir != b"."
                            && dir != b".."
                            && before != Some(b'$')
                            && before != Some(b'{')
                            && find(dirs, &padded).is_none()
                        {
                            keep = false;
                        }
                    }
                }
                out.extend_from_slice(&s[..j + 1]);
                if keep {
                    out.extend_from_slice(name);
                }
                s = &s[e..];
            }
            out.extend_from_slice(s);
            cur = out;
        }
        cur
    }

    /// The line without each use of a changed command that is text, not a run of
    /// it: the name as an argument (`--by fleet-dispatch`, `echo "fleet-dispatch: ..."`) or as the
    /// stem of another file (`fleet-dispatch.conf`). A bare name runs when it starts a command
    /// ([`runs`]). A name after a `/` is a path and stays, and so does every name on a `for` line or
    /// an array line, where the list is run later. Without this, 35 tests of 24 files that print
    /// `fleet-dispatch` as a runner name ran on every fleet-dispatch change: 1,400 of the 6,445
    /// predicted seconds of #3988 (item ci-pr-shard-demand).
    fn bare(&self, line: &[u8]) -> Vec<u8> {
        if self.bare.is_empty() {
            return line.to_vec();
        }
        let i = skip_space(line, 0);
        let for_line = line[i..]
            .strip_prefix(b"for")
            .is_some_and(|t| t.first().is_some_and(|c| blank(*c)));
        if for_line || find(line, b"=(").is_some() {
            return line.to_vec();
        }
        let mut out = Vec::with_capacity(line.len());
        let mut i = 0;
        while i < line.len() {
            let c = line[i];
            if !(c.is_ascii_alphanumeric() || c == b'_') {
                out.push(c);
                i += 1;
                continue;
            }
            let mut e = i;
            while line.get(e).is_some_and(|c| name_byte(*c)) {
                e += 1;
            }
            let tok = &line[i..e];
            let pre = &line[..i];
            let post = &line[e..(e + 2).min(line.len())];
            let pc = pre.last().copied();
            let mut keep = true;
            if self.bare.contains(tok) && pc != Some(b'.') {
                let stem = post.first() == Some(&b'.')
                    && post.get(1).is_some_and(|c| c.is_ascii_alphanumeric());
                keep = !(stem
                    || pc != Some(b'/')
                        && !matches!(post.first(), Some(b'/' | b'@'))
                        && !runs(pre));
            }
            if keep {
                out.extend_from_slice(tok);
            }
            i = e;
        }
        out
    }

    /// The text names a changed file's basename, or names a script of
    /// _TEST_PICK_COND_WORDS and calls a touched function itself, or runs a narrowed entry for a
    /// verb a touched name reaches, read in the test's own text and the helper functions it calls,
    /// not a helper's whole text (ar-8506). Without the norm reading, a third of the unit tier was
    /// picked by 33 of 40 commits on main (ar-3036).
    fn word_hit(&self, named: &[u8], orig: &[u8], seen: &[Vec<u8>]) -> bool {
        if self.words.is_none() && self.cond.is_none() && self.ent.is_none() {
            return false;
        }
        let t = self.norm(named);
        if self.words.as_ref().is_some_and(|g| g.any(&t)) {
            return true;
        }
        if self.cond.as_ref().is_some_and(|g| g.any(&t))
            && self.calls(&uncomment(&[named, b"\n"].concat()))
        {
            return true;
        }
        if self.ent.is_none() {
            return false;
        }
        let files: Vec<Rc<Vec<u8>>> = seen.iter().filter_map(|f| self.file(f)).collect();
        let vt = trim_nl(scope(orig, &files));
        self.verb_hit(&self.norm(&vt))
    }

    /// The text runs a narrowed entry (_TEST_PICK_VERB_*) for a verb a
    /// touched name can reach. An occurrence of the entry counts unless the word after it is a plain
    /// verb no touched name reaches; no word, an option, a variable or an unknown verb counts. When
    /// the entry is safe to source its source lines are not occurrences: a test that sources it and
    /// calls a touched function is the conditional name's.
    fn verb_hit(&self, t: &[u8]) -> bool {
        let Some(ent) = &self.ent else { return false };
        let t = if self.v.get("_TEST_PICK_VERB_GUARD").is_empty() {
            t.to_vec()
        } else {
            self.res.source.without(t)
        };
        let chg = self.v.get("_TEST_PICK_VERB_CHG");
        for line in lines(&t) {
            let s = Subject::new(line);
            let l = s.bytes();
            let mut at = 0;
            while let Some((a, b)) = ent.find(&s, at) {
                if b == a {
                    break;
                }
                at = b;
                let name = &l[a..b];
                let rest = &l[b..];
                if a > 0 && file_byte(l[a - 1]) || rest.first().is_some_and(|c| file_byte(*c)) {
                    continue;
                }
                // A changed entry is also read as text: a test that reads it sees its comment.
                if reads(&l[..a]) {
                    if find(chg, &[b" ", name, b" "].concat()).is_some() {
                        return true;
                    }
                    continue;
                }
                if self.no.contains(&(name.to_vec(), b"*".to_vec())) {
                    continue;
                }
                let r = match rest.first() {
                    Some(b'"' | b'\'') => &rest[1..],
                    _ => rest,
                };
                let r = &r[skip_space(r, 0)..];
                if r.first().is_some_and(u8::is_ascii_alphabetic) {
                    let e = r.iter().position(|c| !name_byte(*c)).unwrap_or(r.len());
                    let ends = r.get(e).is_none_or(|c| blank(*c) || b"\"';|&)".contains(c));
                    if ends && self.no.contains(&(name.to_vec(), r[..e].to_vec())) {
                        continue;
                    }
                }
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
