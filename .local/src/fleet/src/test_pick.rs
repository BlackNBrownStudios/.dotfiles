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
//! changed path in its code, or a test-side file it runs as `$BATS_TEST_DIRNAME/../<dir>/<file>`
//! changed or names that directory, or it names a changed fixture entry, or it loads, names or
//! runs a changed helper or stub (`helpers`); a change to the shared harness picks every file.
//! Each reading below says what it drops and the incident that made it.
//!
//! The judge reads a test's text as bash read it: NUL bytes dropped and trailing newlines cut, as
//! `$(cat)` does, and every ERE through libc's regcomp ([`crate::ere`]), as grep runs it.

use crate::ere::{collate, Ere, Grep, Subject};
use agent_core::pick::graph::Repo;
use agent_core::pick::state::{self, Change, Var};
use agent_core::pick::{reads, uncomment};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A line that sources a file: `. <path>`, `source <path>` or `lazy_lib <paths>` (agent-queue's
/// core.sh sources each on first call), after a command separator. Why: #5967 made agent-queue load
/// its verb libs through lazy_lib, and #6143's change to it picked no phase_close.bats (ar-10305).
/// The source graph's own reading of it is agent_core::pick::graph::sources.
const SOURCE_RE: &[u8] = b"(^|[[:space:];&|({])(\\.|source|lazy_lib)[[:space:]]";

/// The words that put a command next on a line ([`Judge::bare`]'s wrappers).
const WRAPPERS: &[&[u8]] = &[
    b"run", b"exec", b"env", b"then", b"do", b"else", b"elif", b"if", b"while", b"until",
    b"command", b"time", b"timeout", b"nohup", b"sudo", b"xargs", b"bash", b"sh", b"source", b".",
    b"eval", b"watch", b"setsid", b"nice", b"stdbuf", b"flock", b"&&", b"||", b"!",
];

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

/// The lines of `x` as a here-string hands them on (`<<<"$x"`).
fn lines(x: &[u8]) -> impl Iterator<Item = &[u8]> {
    x.split(|c| *c == b'\n')
}

/// The records awk reads from a stream: its lines, less the empty piece after a final newline.
fn records(x: &[u8]) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = lines(x).collect();
    if x.is_empty() || x.ends_with(b"\n") {
        v.pop();
    }
    v
}

/// `$(...)`'s reading of output: trailing newlines cut.
fn trim_nl(mut v: Vec<u8>) -> Vec<u8> {
    while v.last() == Some(&b'\n') {
        v.pop();
    }
    v
}

/// `$(cat)`: NUL bytes dropped and trailing newlines cut.
fn cat(text: &[u8]) -> Vec<u8> {
    trim_nl(text.iter().copied().filter(|c| *c != 0).collect())
}

/// `uncomment <<<"$x"` read by `$(...)`.
fn uncommented(x: &[u8]) -> Vec<u8> {
    trim_nl(uncomment(&[x, b"\n"].concat()))
}

fn join(ls: &[Vec<u8>]) -> Vec<u8> {
    ls.join(&b'\n')
}

fn find(s: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() || n.len() > s.len() {
        return None;
    }
    s.windows(n.len()).position(|w| w == n)
}

/// `[[:space:]]`.
fn space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `[A-Za-z0-9_./-]`: a byte a path or a longer name goes on with.
fn path_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'/' | b'-')
}

/// `[A-Za-z0-9._-]`.
fn file_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')
}

/// `[A-Za-z0-9_-]`.
fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`.
fn ident(w: &[u8]) -> bool {
    w.first().is_some_and(|c| ident_start(*c)) && w.iter().all(|c| ident_byte(*c))
}

fn skip_space(s: &[u8], mut i: usize) -> usize {
    while s.get(i).is_some_and(|c| space(*c)) {
        i += 1;
    }
    i
}

/// awk's `split(s, a, /[[:space:]]+/)`: a leading run gives an empty first field, a trailing one an
/// empty last, and an empty `s` no field.
fn split_space(s: &[u8]) -> Vec<&[u8]> {
    if s.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    let mut i = 0;
    let mut start = 0;
    while i < s.len() {
        if space(s[i]) {
            out.push(&s[start..i]);
            i = skip_space(s, i);
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&s[start..]);
    out
}

/// `read -r x`: leading and trailing blanks cut.
fn trim_read(s: &[u8]) -> &[u8] {
    let blank = |c: &u8| matches!(c, b' ' | b'\t');
    let a = s.iter().position(|c| !blank(c)).unwrap_or(s.len());
    let b = s.iter().rposition(|c| !blank(c)).map_or(a, |b| b + 1);
    &s[a..b.max(a)]
}

/// `s/^@test[[:space:]]+("[^"]*"|'[^']*')/<with>/`: a test's title replaced.
fn untitle(s: &[u8], with: &[u8]) -> Option<Vec<u8>> {
    let r = s.strip_prefix(b"@test")?;
    let i = skip_space(r, 0);
    let q = *r.get(i).filter(|q| i > 0 && matches!(q, b'"' | b'\''))?;
    let close = r[i + 1..].iter().position(|c| *c == q)?;
    Some([with, &r[i + close + 2..]].concat())
}

/// The uses of `name` in `s` dropped, but for one that goes on a longer path or name
/// (`$REPO_ROOT/.local/bin/<name>`): a stub's or fake's naming of itself.
fn unname(s: &[u8], name: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut b = s;
    while let Some(n) = find(b, name) {
        let e = n + name.len();
        let keep = (n > 0 && path_byte(b[n - 1])) || b.get(e).is_some_and(|c| path_byte(*c));
        out.extend_from_slice(&b[..if keep { e } else { n }]);
        b = &b[e..];
    }
    out.extend_from_slice(b);
    out
}

/// `(^|[[:space:];&|(])stub[[:space:]]+[^[:space:]]+[[:space:]]+["']`: its end and the stub's name.
fn stub_head(l: &[u8]) -> Option<(usize, &[u8])> {
    let mut from = 0;
    while let Some(k) = find(&l[from..], b"stub") {
        let p = from + k;
        from = p + 1;
        if p > 0 && !matches!(l[p - 1], b';' | b'&' | b'|' | b'(') && !space(l[p - 1]) {
            continue;
        }
        let a = p + 4;
        let n0 = skip_space(l, a);
        let mut n1 = n0;
        while l.get(n1).is_some_and(|c| !space(*c)) {
            n1 += 1;
        }
        let q = skip_space(l, n1);
        if n0 > a && n1 > n0 && q > n1 && matches!(l.get(q), Some(b'"' | b'\'')) {
            return Some((q + 1, &l[n0..n1]));
        }
    }
    None
}

/// A `stub <name> '<body>'` line without the uses of <name> inside its quoted
/// body, which are the fake naming itself. A use that is part of a path (a passthrough's `exec
/// "$REPO_ROOT/.local/bin/<name>"`) or anything after the body stays.
fn unstub(l: &[u8]) -> Vec<u8> {
    let Some((end, name)) = stub_head(l) else {
        return l.to_vec();
    };
    let (head, rest) = l.split_at(end);
    let q = head[end - 1];
    let mut i = 0;
    while i < rest.len() {
        if q == b'"' && rest[i] == b'\\' {
            i += 1;
        } else if rest[i] == q {
            break;
        }
        i += 1;
    }
    let (body, tail) = rest.split_at(i.min(rest.len()));
    [head, &unname(body, name), tail].concat()
}

/// `^[[:space:]]*(assert_(output|line|equal|called|not_called)|refute_(output|line))([[:space:]]|$)`.
fn assertion(l: &[u8]) -> bool {
    let r = &l[skip_space(l, 0)..];
    [
        &b"assert_output"[..],
        b"assert_line",
        b"assert_equal",
        b"assert_called",
        b"assert_not_called",
        b"refute_output",
        b"refute_line",
    ]
    .iter()
    .any(|w| {
        r.strip_prefix(*w)
            .is_some_and(|t| t.first().is_none_or(|c| space(*c)))
    })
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
                .is_some_and(|t| t.first().is_some_and(|c| space(*c)))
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
        let v = Vars::of(lists);
        let set = |k: &str| -> HashSet<Vec<u8>> {
            lines(v.get(k))
                .filter(|l| !l.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        };
        let bare = [v.get("_TEST_PICK_BARE"), v.get("_TEST_PICK_VERB_NAMES")];
        let bare = if bare.concat().is_empty() {
            HashSet::new()
        } else {
            lines(&bare.join(&b'\n'))
                .filter(|l| !l.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        };
        let par = [
            v.get("_TEST_PICK_PARENTS"),
            v.get("_TEST_PICK_VERB_PARENTS"),
        ];
        let mut parents: Vec<(Vec<u8>, Vec<u8>)> = vec![];
        if !par.concat().is_empty() {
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
        }
        let no = lines(v.get("_TEST_PICK_VERB_NO"))
            .map(|l| {
                let mut f = l.split(|c| space(*c)).filter(|w| !w.is_empty());
                let a = f.next().unwrap_or_default().to_vec();
                (a, f.next().unwrap_or_default().to_vec())
            })
            .collect();
        let ent = v.get("_TEST_PICK_VERB_ENT");
        let dirs = ancestors(changed);
        let dirs = (!dirs.is_empty()).then(|| {
            Grep::new(
                &[
                    &br#"(^|[^A-Za-z0-9._/-]|(\$\{?[A-Za-z_][A-Za-z0-9_]*\}?"?|~|\.\.?|\))/)("#[..],
                    &dirs,
                    br#")/($|[*"'[:space:]);])"#,
                ]
                .concat(),
            )
        });
        let own = lines(v.get("_TEST_PICK_OWN")).map(<[u8]>::to_vec).collect();
        let calls = lines(v.get("_TEST_PICK_CALLS"))
            .map(<[u8]>::to_vec)
            .collect();
        Judge {
            root: root.to_path_buf(),
            full,
            dirs,
            ext: set("_TEST_PICK_EXT"),
            own,
            libs: set("_TEST_PICK_LIBS"),
            calls,
            bare,
            parents,
            no,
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
        if self.full {
            return true;
        }
        if self.in_ext(test) || self.own(test) {
            return true;
        }
        let orig = cat(text);
        let mut text = orig.clone();
        let dir = match test.iter().rposition(|c| *c == b'/') {
            Some(i) => &test[..i],
            None => test,
        };
        let mut seen: Vec<Vec<u8>> = vec![];
        // A file the test loads from beside it (`load 'fleet_dispatch/common'`) is part of its
        // text, and a change to it picks the test; so is a file that one loads, to any depth. bats
        // resolves `load x` against the test's own directory, as x.bash and then x. A helper
        // (../helpers) is matched by _TEST_PICK_HELPER_RE below.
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
                    return true;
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
        // A shared helper that reads a repo file for the tests that load it names that file as the
        // default of an expansion (panel.bash: TMUX_CONF="${TMUX_CONF:-$REPO_ROOT/.tmux.conf}"), so
        // a test that loads it names the file: watch_bind.bats asserts binds only through bind_for,
        // and #2276's .tmux.conf change was not picked and passed CI against the old bind (ar-2652).
        // Only a default counts: sandbox.bash names every subject as a plain path.
        let mut add = vec![];
        for l in lines(&text) {
            let Some(rel) = load_arg(l).and_then(|r| r.strip_prefix(b"../helpers/")) else {
                continue;
            };
            for inc in self.defaults(trim_read(rel)).iter() {
                add.extend_from_slice(b"\n$REPO_ROOT/");
                add.extend_from_slice(inc);
            }
        }
        text.extend_from_slice(&add);
        // A test-side file the test runs from a sibling directory of tests/ (`node --test
        // "$BATS_TEST_DIRNAME/../agent-web/readers.test.mjs"`) picks the test when it changes, and
        // the directories it names count as the test's (the last check below): readers.test.mjs
        // reads .local/src/agent-web/src/, so #3200's change there was not picked (ar-4674). Its
        // words do not count. helpers and vendor are the harness; a fixture is data, matched below.
        // A file directly in tests/ is one the test names by basename already.
        let up: &[u8] = match dir.iter().rposition(|c| *c == b'/') {
            Some(i) => &dir[..i],
            None => b".",
        };
        let mut side = vec![];
        if find(&text, b"BATS_TEST_DIRNAME").is_some() {
            let mut refs: Vec<Vec<u8>> = self
                .res
                .side
                .each(&text)
                .into_iter()
                .filter_map(|m| find(&m, b"/../").map(|i| m[i + 4..].to_vec()))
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
                    return true;
                }
                let Some(t) = self.file(&inc) else { continue };
                if seen.contains(&inc) {
                    continue;
                }
                seen.push(inc);
                side.push(b'\n');
                side.extend_from_slice(&cat(&t));
            }
        }
        // A script the shared helpers name for every test (sandbox.bash: AGENT_ASK="$REPO_ROOT/
        // .local/bin/agent-ask") is named where the test's code uses its variable:
        // questions_panel.bats runs agent-ask only as "$AGENT_ASK", so #2385's agent-ask change was
        // not picked and went red on main (ar-4309).
        let mut code = uncommented(&text);
        if let Some(alias) = &self.alias {
            let used: HashSet<Vec<u8>> = alias
                .each(&code)
                .iter()
                .map(|m| alias_var(m).to_vec())
                .collect();
            let mut add = vec![];
            if !used.is_empty() {
                for l in lines(self.v.get("_TEST_PICK_ALIASES")) {
                    let mut f = l.split(|c| space(*c)).filter(|w| !w.is_empty());
                    let var = f.next().unwrap_or_default();
                    if !used.contains(var) {
                        continue;
                    }
                    let r = trim_read(l);
                    let r = trim_read(&r[r.iter().position(|c| space(*c)).unwrap_or(r.len())..]);
                    add.extend_from_slice(b"\n$REPO_ROOT/");
                    add.extend_from_slice(r);
                }
            }
            code.extend_from_slice(&add);
            text.extend_from_slice(&add);
        }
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
        // A reference starts the path or follows a root: `$VAR/`, `"$VAR"/`, `${VAR}/`, `~/`,
        // `./`, `../` or `$(...)/`; after any other `/` it is a deeper directory of the same name
        // (`.local/src/docs/` is not `docs/`). After the slash comes `*`, a quote, a space, `)`, `;`
        // or the line end, so `<dir>/<file>` is a path to one file. A copy's destination is not a
        // reference (undest); nor is a comment (ar-8506).
        let Some(dirs) = &self.dirs else { return false };
        let all = [code, side].concat();
        dirs.any(&all) && dirs.any(&self.res.undest(&all))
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
            .map(|t| Rc::new(trim_nl(uncomment(&t))));
        self.hops.borrow_mut().insert(r.to_vec(), b.clone());
        b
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
                while l.get(e).is_some_and(|c| ident_byte(*c)) {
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
            .is_some_and(|t| t.first().is_some_and(|c| space(*c)));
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
                    let ends = r.get(e).is_none_or(|c| space(*c) || b"\"';|&)".contains(c));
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

/// `sed -E 's/^[[:space:]]*load[[:space:]]+['"]?([^'" ]+).*/\1/p'`: what a `load` line loads.
fn load_arg(l: &[u8]) -> Option<&[u8]> {
    let i = skip_space(l, 0);
    let r = l[i..].strip_prefix(b"load")?;
    let j = skip_space(r, 0);
    if j == 0 {
        return None;
    }
    let j = if matches!(r.get(j), Some(b'"' | b'\'')) {
        j + 1
    } else {
        j
    };
    let k = r[j..]
        .iter()
        .position(|c| matches!(c, b'"' | b'\'' | b' '))
        .map_or(r.len(), |k| j + k);
    (k > j).then(|| trim_read(&r[j..k]))
}

/// The variable of an alias use (`sed -E 's/^\$\{?([A-Za-z0-9_]+).*/\1/'`).
fn alias_var(m: &[u8]) -> &[u8] {
    let Some(r) = m.strip_prefix(b"$") else {
        return m;
    };
    let r = r.strip_prefix(b"{").unwrap_or(r);
    let e = r.iter().position(|c| !ident_byte(*c)).unwrap_or(r.len());
    if e == 0 {
        m
    } else {
        &r[..e]
    }
}

/// The repo paths `$REPO_ROOT/<path>` names in `code` (`grep -oE '\$\{?REPO_ROOT\}?/[A-Za-z0-9._/-]+'`),
/// each once.
fn repo_refs(code: &[u8]) -> BTreeSet<Vec<u8>> {
    let mut out = BTreeSet::new();
    let mut i = 0;
    while let Some(k) = code[i..].iter().position(|c| *c == b'$') {
        let p = i + k;
        i = p + 1;
        let mut j = p + 1;
        if code.get(j) == Some(&b'{') {
            j += 1;
        }
        let Some(r) = code[j..].strip_prefix(b"REPO_ROOT") else {
            continue;
        };
        j += 9;
        if r.first() == Some(&b'}') {
            j += 1;
        }
        if code.get(j) != Some(&b'/') {
            continue;
        }
        let s = j + 1;
        let mut e = s;
        while code.get(e).is_some_and(|c| path_byte(*c)) {
            e += 1;
        }
        if e > s {
            out.insert(code[s..e].to_vec());
            i = e;
        }
    }
    out
}

/// `s#[A-Za-z0-9._-]+[/@]#/#g`: each path reduced to its last part, a systemd unit to its suffix.
fn to_last(l: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(l.len());
    let mut i = 0;
    while i < l.len() {
        if !file_byte(l[i]) {
            out.push(l[i]);
            i += 1;
            continue;
        }
        let mut e = i;
        while l.get(e).is_some_and(|c| file_byte(*c)) {
            e += 1;
        }
        if matches!(l.get(e), Some(b'/' | b'@')) {
            out.push(b'/');
            i = e + 1;
        } else {
            out.extend_from_slice(&l[i..e]);
            i = e;
        }
    }
    out
}

/// Whether a bare name after `pre` starts a command: first on its line or after `|`, `;`, `&`,
/// `(`, `{`, a backtick or `!`, after a wrapper word (and its own arguments: `timeout 10 X`,
/// `nice -n 5 X`, `sudo -u u X`), after a `VAR=value` prefix, as the value of an assignment, or as
/// the first word of a quoted body (`stub x 'fleet-dispatch kick'`, `bash -c '...'`).
fn runs(pre: &[u8]) -> bool {
    let mut q = pre;
    let mut adj = false;
    if matches!(q.last(), Some(b'"' | b'\'')) {
        adj = true;
        q = &q[..q.len() - 1];
    }
    let e = q.iter().rposition(|c| !space(*c)).map_or(0, |i| i + 1);
    let q = &q[..e];
    if q.is_empty() || b"|&;({`!=)".contains(q.last().unwrap()) {
        return true;
    }
    let t = split_space(q);
    let strip = |w: &[u8]| -> Vec<u8> {
        let i = w
            .iter()
            .position(|c| !matches!(c, b'"' | b'\'' | b'('))
            .unwrap_or(w.len());
        w[i..].to_vec()
    };
    let last = strip(t[t.len() - 1]);
    let num_opt = last.len() > 1 && last[0] == b'-' && last[1..].iter().all(u8::is_ascii_digit);
    if WRAPPERS.contains(&last.as_slice())
        || num_opt
        || last == b"--separate-stderr"
        || last == b"--keep-empty-lines"
    {
        return true;
    }
    for j in (0..t.len()).rev() {
        let w1 = strip(t[j]);
        if WRAPPERS.contains(&w1.as_slice()) {
            return true;
        }
        let numeric = w1.first().is_some_and(u8::is_ascii_digit)
            && w1
                .iter()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() || *c == b'.');
        let flag_arg = j > 0
            && t[j - 1].len() == 2
            && t[j - 1][0] == b'-'
            && t[j - 1][1].is_ascii_alphabetic();
        if w1.first() == Some(&b'-') || numeric || flag_arg {
            continue;
        }
        break;
    }
    if adj && (last == b"-c" || stub_named(q)) {
        return true;
    }
    if !adj {
        if let Some(eq) = last.iter().position(|c| *c == b'=') {
            if ident(&last[..eq]) {
                let k = &last[eq + 1..];
                let open = |qc: u8| k.first() == Some(&qc) && !(k.len() >= 3 && k.ends_with(&[qc]));
                return !open(b'"') && !open(b'\'');
            }
        }
    }
    false
}

/// `^[[:space:]]*stub[[:space:]]+[^[:space:]]+$`.
fn stub_named(q: &[u8]) -> bool {
    let i = skip_space(q, 0);
    let Some(r) = q[i..].strip_prefix(b"stub") else {
        return false;
    };
    let j = skip_space(r, 0);
    j > 0 && j < r.len() && r[j..].iter().all(|c| !space(*c))
}

/// Whether a name after `pre` is an argument of a command that only reads it: sed, grep, cat, a test.
fn reads(pre: &[u8]) -> bool {
    let seg = match pre.iter().rposition(|c| b";&|(`".contains(c)) {
        Some(i) => &pre[i + 1..],
        None => pre,
    };
    let w = split_space(seg);
    let assign = |x: &[u8]| {
        x.iter()
            .position(|c| *c == b'=')
            .is_some_and(|e| ident(&x[..e]))
    };
    let Some(k) = w
        .iter()
        .position(|x| !(x.is_empty() || *x == b"run" || x.starts_with(b"-") || assign(x)))
    else {
        return false;
    };
    let c = match w[k].first() {
        Some(b'"' | b'\'') => &w[k][1..],
        _ => w[k],
    };
    READERS.contains(&c) || (matches!(c, b"sh" | b"bash") && w.get(k + 1) == Some(&&b"-n"[..]))
}

/// The plain words of a line (a comment, a @test title and a word with a - . / or $ in it are no call).
fn tokens(s: &[u8], used: &mut HashSet<Vec<u8>>) {
    let i = skip_space(s, 0);
    if s.get(i) == Some(&b'#') {
        return;
    }
    let s = untitle(s, b"@test").unwrap_or_else(|| s.to_vec());
    let cut = s
        .windows(2)
        .position(|w| space(w[0]) && w[1] == b'#')
        .unwrap_or(s.len());
    let delim = |c: &u8| space(*c) || b";&|()<>\"`{}'".contains(c);
    for w in s[..cut].split(delim) {
        if ident(w) {
            used.insert(w.to_vec());
        }
    }
}

/// A column-0 function header: `name() {` or `function name {`, and its name.
fn header(l: &[u8]) -> Option<&[u8]> {
    let (r, kw) = match l.strip_prefix(b"function") {
        Some(r) if r.first().is_some_and(|c| space(*c)) => (&r[skip_space(r, 0)..], true),
        _ => (l, false),
    };
    if !r.first().is_some_and(|c| ident_start(*c)) {
        return None;
    }
    let e = r.iter().position(|c| !ident_byte(*c)).unwrap_or(r.len());
    let mut j = skip_space(r, e);
    let paren = r[j..].starts_with(b"()");
    if paren {
        j = skip_space(r, j + 2);
    }
    if r.get(j) != Some(&b'{') {
        return None;
    }
    if !kw && !paren {
        return None;
    }
    // `function` alone matched as the name when no space follows it: `function{` is no header.
    Some(&r[..e])
}

/// A header that closes its body on its own line: as many `{` as `}`, and a `}` that ends it (a
/// comment after it aside).
fn one_liner(l: &[u8]) -> bool {
    let o = l.iter().filter(|c| **c == b'{').count();
    let c = l.iter().filter(|c| **c == b'}').count();
    o == c
        && l.iter().enumerate().any(|(i, c)| {
            *c == b'}' && {
                let j = skip_space(l, i + 1);
                j == l.len() || l[j] == b'#'
            }
        })
}

/// The test's text with each helper file cut to its top-level lines and the
/// functions the text calls, to any depth. A helper that many tests load holds every test's setup,
/// so its text names the entry for tests that never call that function:
/// fleet_dispatch/common.bash has a `stub fleet-dispatch` passthrough and a `refuses` runner that
/// 99 files carried (ar-8506). A function is a column-0 `name() {` that ends at a column-0 `}` or on
/// its own line; a file with a function it cannot read to the end stays whole. setup and teardown
/// run without a call. The bodies come in the order they were defined; every reader takes lines.
fn scope(orig: &[u8], files: &[Rc<Vec<u8>>]) -> Vec<u8> {
    let mut used: HashSet<Vec<u8>> = [
        "setup",
        "teardown",
        "setup_file",
        "teardown_file",
        "setup_suite",
        "teardown_suite",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    let mut out: Vec<Vec<u8>> = vec![];
    for l in lines(orig) {
        out.push(l.to_vec());
        tokens(l, &mut used);
    }
    let mut names: Vec<Vec<u8>> = vec![];
    let mut body: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut bfile: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut force: HashSet<usize> = HashSet::new();
    for (fi, text) in files.iter().enumerate() {
        let mut open: Option<Vec<u8>> = None;
        let mut cur: Vec<&[u8]> = vec![];
        for l in records(text) {
            cur.push(l);
            match &open {
                None => {
                    if let Some(name) = header(l) {
                        let name = name.to_vec();
                        let b = body.entry(name.clone()).or_insert_with(|| {
                            names.push(name.clone());
                            vec![]
                        });
                        b.push(b'\n');
                        b.extend_from_slice(l);
                        bfile.insert(name.clone(), fi);
                        if one_liner(l) {
                            cur.clear();
                        } else {
                            open = Some(name);
                        }
                        continue;
                    }
                    out.push(l.to_vec());
                    tokens(l, &mut used);
                    cur.clear();
                }
                Some(f) => {
                    let b = body.get_mut(f).expect("an open function has a body");
                    b.push(b'\n');
                    b.extend_from_slice(l);
                    if l.first() == Some(&b'}') {
                        open = None;
                        cur.clear();
                    }
                }
            }
        }
        if open.is_some() {
            force.insert(fi);
            for c in cur {
                out.push(c.to_vec());
                tokens(c, &mut used);
            }
        }
    }
    let mut inc: HashSet<Vec<u8>> = HashSet::new();
    loop {
        let mut ch = false;
        for n in &names {
            if inc.contains(n) || !(used.contains(n) || force.contains(&bfile[n])) {
                continue;
            }
            inc.insert(n.clone());
            out.push(body[n].clone());
            tokens(&body[n], &mut used);
            ch = true;
        }
        if !ch {
            break;
        }
    }
    join(&out)
}

#[cfg(test)]
#[path = "test_pick_tests.rs"]
mod tests;
