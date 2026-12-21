//! The test picker's state for one change list (plan plesa-wlak-me-through-expressive-hamster
//! P213), each built once a list as named variables: the judge (fleet::test_pick, P214) reads them
//! in process, and `.local/lib/test-pick.sh` evals [`helpers`] as shell assignments ([`shell`]):
//!
//! - [`helpers`]: what a change to a test helper or stub reaches (`_TEST_PICK_HELPER_RE`,
//!   `_TEST_PICK_STUB_RE`, `_TEST_PICK_STUBS`, `_TEST_PICK_STUB_CALLERS`, `_TEST_PICK_HELPER_FULL`).
//! - [`expand`]: the change with the scripts that source a changed lib or call a changed stub, as
//!   far as the call closure ([`close`]) reaches, and the verbs of an entry read by function
//!   (`_TEST_PICK_EXT`, `_TEST_PICK_LIBS`, `_TEST_PICK_CALLS`, `_TEST_PICK_VERB_*` and the rest).
//! - [`names`]: the words and paths a test's text is matched against (`_TEST_PICK_WORDS` and the rest).
//! - [`aliases`]: the `VAR="$REPO_ROOT/<path>"` variables the shared helpers define.
//!
//! Each list is printed in byte order: every reader takes it as a set (`grep -xF`, an awk array,
//! an ERE alternation). A regex the shell keeps (TEST_PICK_HARNESS_RE, _TEST_PICK_ENTRY_RE) comes
//! in as a predicate, so it has one home.

use super::close::close;
use super::graph::{basename, find, name_byte, read_lines, Repo};
use super::reads::{bounded, naming, touched};
use super::{blank, records, uncomment};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};

type Set = BTreeSet<Vec<u8>>;
/// One shell variable and its value.
pub type Var = (&'static str, Vec<u8>);

/// The bytes an ERE reads as operators: `][\.*^$+?(){}|`.
const META: &[u8] = b"][\\.*^$+?(){}|";

/// `vars` as shell assignments, one a line, each value single-quoted.
pub fn shell(vars: &[Var]) -> Vec<u8> {
    let mut out = vec![];
    for (k, v) in vars {
        out.extend_from_slice(k.as_bytes());
        out.extend_from_slice(b"='");
        for c in v {
            if *c == b'\'' {
                out.extend_from_slice(b"'\\''");
            } else {
                out.push(*c);
            }
        }
        out.extend_from_slice(b"'\n");
    }
    out
}

/// The items one a line, none trailing.
fn joined<T: AsRef<[u8]>>(items: impl IntoIterator<Item = T>) -> Vec<u8> {
    let mut out = vec![];
    for (i, x) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        out.extend_from_slice(x.as_ref());
    }
    out
}

/// The non-empty lines of `text`, as a set.
fn set_of(text: &[u8]) -> Set {
    records(text)
        .into_iter()
        .filter(|l| !l.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// Each of `names` (an empty one skipped) with its ERE operators escaped, joined by `|`.
fn alternation<'a>(names: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = vec![];
    for n in names.into_iter().filter(|n| !n.is_empty()) {
        if !out.is_empty() {
            out.push(b'|');
        }
        for c in n {
            if META.contains(c) {
                out.push(b'\\');
            }
            out.push(*c);
        }
    }
    out
}

/// A name character: `[A-Za-z0-9_-]`, and `.` too with `dot`.
fn name_char(c: u8, dot: bool) -> bool {
    name_byte(c) && (dot || c != b'.')
}

/// `names` as one ERE alternation bounded by anything but a name character ([`name_char`]);
/// empty for no name. With `dot` the alternation is bounded like a path.
pub fn word_re<'a>(names: impl IntoIterator<Item = &'a [u8]>, dot: bool) -> Vec<u8> {
    let o = alternation(names);
    if o.is_empty() {
        return o;
    }
    let c: &[u8] = if dot { b"A-Za-z0-9._-" } else { b"A-Za-z0-9_-" };
    [b"(^|[^", c, b"])(", &o, b")($|[^", c, b"])"].concat()
}

/// Whether `text` matches [`word_re`]`(words, dot)`: a word with no name character on either side.
pub fn word_hit(text: &[u8], words: &[&[u8]], dot: bool) -> bool {
    words.iter().filter(|w| !w.is_empty()).any(|w| {
        let mut from = 0;
        while let Some(j) = find(&text[from..], w) {
            let k = from + j;
            let left = k == 0 || !name_char(text[k - 1], dot);
            let right = text.get(k + w.len()).is_none_or(|c| !name_char(*c, dot));
            if left && right {
                return true;
            }
            from = k + 1;
        }
        false
    })
}

/// The path's directory part, `.` for none, as `dirname` prints it for a repo path.
fn dirname(p: &[u8]) -> &[u8] {
    match p.iter().rposition(|c| *c == b'/') {
        Some(0) => b"/",
        Some(i) => &p[..i],
        None => b".",
    }
}

/// The path's last two parts as awk -F/ reads them: `$(NF-1)`, `""` for a path with no `/`.
fn parent(p: &[u8]) -> &[u8] {
    let mut it = p.rsplit(|c| *c == b'/');
    it.next();
    it.next().unwrap_or_default()
}

/// Whether `f` is a bash script by its first line: `#!` naming bash or sh.
pub fn bash_entry(repo: &Repo, f: &[u8]) -> bool {
    let Some(text) = repo.read(f) else {
        return false;
    };
    let line = text.split(|c| *c == b'\n').next().unwrap_or_default();
    if !line.starts_with(b"#!") {
        return false;
    }
    let end = |k: usize| line.get(k).is_none_or(|c| blank(*c));
    (2..line.len()).any(|i| {
        line[i..].starts_with(b"bash") && end(i + 4)
            || matches!(line[i], b'/' | b' ') && line[i + 1..].starts_with(b"sh") && end(i + 3)
    })
}

/// The functions the change from `base` to HEAD touches in `file` ([`touched`]), None for the
/// whole file: no base, or a side or the diff that does not read or reads empty.
pub fn touched_in(repo: &Repo, base: &[u8], file: &[u8]) -> Option<BTreeSet<String>> {
    if base.is_empty() {
        return None;
    }
    let text = |args: &[&[u8]]| {
        let mut t = repo.git(args)?;
        while t.last() == Some(&b'\n') {
            t.pop();
        }
        (!t.is_empty()).then_some(t)
    };
    let old = text(&[b"show", &[base, b":", file].concat()])?;
    let new = text(&[b"show", &[b"HEAD:", file].concat()])?;
    let diff = text(&[
        b"diff",
        b"-U0",
        b"--no-color",
        b"--no-ext-diff",
        base,
        b"HEAD",
        b"--",
        file,
    ])?;
    touched(&old, &new, &diff)
}

/// The basenames with an extension that two or more files outside tests/ share (README.md, lib.rs).
fn shared(files: &[Vec<u8>]) -> HashSet<Vec<u8>> {
    let mut n: HashMap<&[u8], u32> = HashMap::new();
    for f in files.iter().filter(|f| !f.starts_with(b"tests/")) {
        let b = basename(f);
        if b.len() > 1 && b[1..].contains(&b'.') {
            *n.entry(b).or_default() += 1;
        }
    }
    n.into_iter()
        .filter(|(_, k)| *k > 1)
        .map(|(b, _)| b.to_vec())
        .collect()
}

/// The words and parent/name paths a test's text is matched
/// against, for `changed` (one a line) with the libs [`expand`] narrowed (`libs`). A shared
/// basename ([`shared`]) is matched as `<parent>/<name>`; an extensionless name under a bin/
/// directory is a command, matched where it runs (`_TEST_PICK_BARE`).
pub fn names(repo: &Repo, changed: &[u8], libs: &[u8]) -> Vec<Var> {
    let files = repo.git_lines(&[b"ls-files"]);
    let sh = shared(&files);
    let lines: Vec<&[u8]> = records(changed)
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
    let own = |b: &&[u8]| !b.is_empty() && !sh.contains(*b);
    let bare: BTreeSet<&[u8]> = lines
        .iter()
        .filter(|l| l.starts_with(b"bin/") || find(l, b"/bin/").is_some())
        .map(|l| basename(l))
        .filter(|b| own(b) && !b.contains(&b'.'))
        .collect();
    let words: BTreeSet<&[u8]> = lines.iter().map(|l| basename(l)).filter(own).collect();
    let parents: BTreeSet<Vec<u8>> = lines
        .iter()
        .filter(|l| own(&basename(l)))
        .map(|l| [basename(l), b"\t", parent(l)].concat())
        .collect();
    let paths: BTreeSet<Vec<u8>> = lines
        .iter()
        .filter(|l| l.contains(&b'/') && sh.contains(basename(l)))
        .map(|l| [parent(l), b"/", basename(l)].concat())
        .collect();
    let path_bases: HashSet<&[u8]> = paths.iter().map(|p| basename(p)).collect();
    let shared_files: Vec<&Vec<u8>> = files
        .iter()
        .filter(|f| path_bases.contains(basename(f)))
        .collect();
    let narrowed = set_of(libs);
    let hop: BTreeSet<&[u8]> = lines
        .iter()
        .copied()
        .filter(|l| l.contains(&b'/') && !narrowed.contains(*l))
        .collect();
    vec![
        ("_TEST_PICK_BARE", joined(&bare)),
        ("_TEST_PICK_WORDS", word_re(words.iter().copied(), false)),
        ("_TEST_PICK_PARENTS", joined(&parents)),
        ("_TEST_PICK_PATHS", joined(&paths)),
        (
            "_TEST_PICK_PATHS_RE",
            alternation(paths.iter().map(Vec::as_slice)),
        ),
        ("_TEST_PICK_SHARED_FILES", joined(shared_files)),
        ("_TEST_PICK_FIXTURES", fixtures_re(&lines)),
        ("_TEST_PICK_HOP", word_re(hop.iter().copied(), true)),
        (
            "_TEST_PICK_HOP_LIB",
            word_re(narrowed.iter().map(Vec::as_slice), true),
        ),
    ]
}

/// One ERE for a test that names a changed fixture set (`tests/fixtures/<set>/...`) as a path or
/// by `sandbox_init <set>`; empty for none.
fn fixtures_re(lines: &[&[u8]]) -> Vec<u8> {
    let sets: BTreeSet<&[u8]> = lines
        .iter()
        .filter_map(|l| l.strip_prefix(b"tests/fixtures/"))
        .map(|r| r.split(|c| *c == b'/').next().unwrap_or_default())
        .filter(|t| !t.is_empty())
        .collect();
    let fx = alternation(sets.iter().copied());
    if fx.is_empty() {
        return fx;
    }
    [
        &b"(fixtures/|sandbox_init[[:space:]]+)("[..],
        &fx,
        b")($|[^A-Za-z0-9._-])",
    ]
    .concat()
}

/// The length of the shell name `[A-Za-z_][A-Za-z0-9_]*` that starts `s`, None for none.
fn name_len(s: &[u8]) -> Option<usize> {
    s.first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        .then(|| {
            s.iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count()
        })
}

/// Where the text after `kw` and its blanks starts, when `l` holds `kw` and a blank at `i`.
fn after_word(l: &[u8], i: usize, kw: &[u8]) -> Option<usize> {
    let k = i + kw.len();
    (l[i..].starts_with(kw) && l.get(k).is_some_and(|c| blank(*c)))
        .then(|| k + l[k..].iter().take_while(|c| blank(**c)).count())
}

/// The files a stub's caller can be by extension (an extensionless script with a shebang too).
const CODE_EXT: &[&[u8]] = &[
    b".sh", b".bash", b".zsh", b".py", b".pl", b".lua", b".rb", b".js", b".mjs", b".ts", b".rs",
];

/// `^(function[[:space:]]+)?NAME[[:space:]]*\(\)` at the start of `l`: the name and the rest of
/// the line after the `()`.
fn fn_header(l: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = |p: usize| {
        let s = &l[p..];
        let n = name_len(s)?;
        let k = n + s[n..].iter().take_while(|c| blank(**c)).count();
        s[k..].starts_with(b"()").then(|| (&s[..n], &s[k + 2..]))
    };
    after_word(l, 0, b"function").and_then(at).or_else(|| at(0))
}

/// The stubs and every helper function whose body names one, or names a function found so far,
/// to a fixed point (ss_answer, ss_stub): `text` is the helpers' code, a function read from its
/// `name()` line to a line that starts with `}` (or that line alone when its braces balance).
fn stub_aliases(text: &[u8], stubs: &[&[u8]]) -> BTreeSet<Vec<u8>> {
    let mut body: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut cur: Option<Vec<u8>> = None;
    for l in records(text) {
        match &cur {
            None => {
                let Some((name, rest)) = fn_header(l) else {
                    continue;
                };
                body.insert(name.to_vec(), rest.to_vec());
                let n = |b: u8| l.iter().filter(|c| **c == b).count();
                if n(b'{') != n(b'}') {
                    cur = Some(name.to_vec());
                }
            }
            Some(f) => {
                let b = body.get_mut(f).expect("an open function has a body");
                b.push(b'\n');
                b.extend_from_slice(l);
                if l.starts_with(b"}") {
                    cur = None;
                }
            }
        }
    }
    let mut w: BTreeSet<Vec<u8>> = stubs
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_vec())
        .collect();
    loop {
        let new: Vec<Vec<u8>> = body
            .iter()
            .filter(|(f, b)| !w.contains(*f) && w.iter().any(|x| bounded(b, x)))
            .map(|(f, _)| f.clone())
            .collect();
        if new.is_empty() {
            return w;
        }
        w.extend(new);
    }
}

/// What a change to a file under tests/helpers outside the shared
/// harness (`harness`, TEST_PICK_HARNESS_RE) reaches.
///
/// - `_TEST_PICK_HELPER_RE`: a test's code that names a changed helper as `helpers/<path>`, or a
///   helper whose code names one by its basename (hypr.bash runs hypr-lua-dump.lua).
/// - `_TEST_PICK_STUB_RE`: a changed stub's name or a helper function whose body names it, to any
///   depth ([`stub_aliases`]).
/// - `_TEST_PICK_STUBS`: the changed stubs' names, one a line.
/// - `_TEST_PICK_STUB_CALLERS`: the tracked code outside tests/ that names a changed stub, outside a
///   comment where the language's comments are `#`.
/// - `_TEST_PICK_HELPER_FULL`: 1 when a harness file names a changed helper other than a stub.
pub fn helpers(repo: &Repo, changed: &[u8], harness: &dyn Fn(&[u8]) -> bool) -> Vec<Var> {
    let lines = records(changed);
    let changed_helpers: Vec<&[u8]> = lines
        .iter()
        .copied()
        .filter(|l| {
            l.starts_with(b"tests/helpers/")
                && !harness(l)
                && !l.starts_with(b"tests/helpers/stubs/")
        })
        .collect();
    let stubs: Vec<&[u8]> = lines
        .iter()
        .filter_map(|l| l.strip_prefix(b"tests/helpers/stubs/"))
        .filter(|s| !s.contains(&b'/'))
        .collect();
    let (mut re, mut full, mut stub_re, mut callers) = (vec![], false, vec![], vec![]);
    if !changed_helpers.is_empty() || !stubs.is_empty() {
        (re, full, stub_re, callers) = helper_state(repo, &changed_helpers, &stubs, harness);
    }
    vec![
        ("_TEST_PICK_HELPER_RE", re),
        ("_TEST_PICK_STUB_RE", stub_re),
        ("_TEST_PICK_STUBS", joined(&stubs)),
        ("_TEST_PICK_STUB_CALLERS", joined(callers)),
        (
            "_TEST_PICK_HELPER_FULL",
            if full { b"1".to_vec() } else { vec![] },
        ),
    ]
}

/// [`helpers`]' values for a change with a helper or a stub in it: the helper ERE, whether a
/// harness file names a changed helper, the stub ERE and the stubs' callers.
fn helper_state(
    repo: &Repo,
    changed_helpers: &[&[u8]],
    stubs: &[&[u8]],
    harness: &dyn Fn(&[u8]) -> bool,
) -> (Vec<u8>, bool, Vec<u8>, Vec<Vec<u8>>) {
    let hfiles = repo.git_lines(&[b"ls-files", b"tests/helpers/*.bash"]);
    let code: Vec<Option<Vec<u8>>> = hfiles
        .iter()
        .map(|f| repo.read(f).map(|t| uncomment(&t)))
        .collect();
    let helper_code: Vec<(&Vec<u8>, &Vec<u8>)> = hfiles
        .iter()
        .zip(&code)
        .filter_map(|(f, t)| Some((f, t.as_ref()?)))
        .collect();
    let (mut re, mut full, mut stub_re, mut callers) = (vec![], false, vec![], vec![]);
    if !changed_helpers.is_empty() {
        (re, full) = helper_re(changed_helpers, &helper_code, harness);
    }
    if !stubs.is_empty() {
        let all: Vec<u8> = code.iter().flatten().flatten().copied().collect();
        let aliases = stub_aliases(&all, stubs);
        stub_re = word_re(aliases.iter().map(Vec::as_slice), true);
        callers = stub_callers(repo, stubs);
    }
    (re, full, stub_re, callers)
}

/// `_TEST_PICK_HELPER_RE` for the changed helpers, and whether a harness file names one: each
/// helper's uncommented `code` is read for a changed helper's basename.
fn helper_re(
    changed: &[&[u8]],
    code: &[(&Vec<u8>, &Vec<u8>)],
    harness: &dyn Fn(&[u8]) -> bool,
) -> (Vec<u8>, bool) {
    let bases: Vec<&[u8]> = changed.iter().map(|h| basename(h)).collect();
    let mut rels: BTreeSet<&[u8]> = changed.iter().copied().collect();
    let mut full = false;
    for (f, text) in code {
        if changed.contains(&&f[..]) || !word_hit(text, &bases, true) {
            continue;
        }
        if harness(f) {
            full = true;
        } else {
            rels.insert(f);
        }
    }
    let rels: BTreeSet<&[u8]> = rels
        .into_iter()
        .map(|r| {
            let r = r.strip_prefix(b"tests/").unwrap_or(r);
            r.strip_suffix(b".bash").unwrap_or(r)
        })
        .collect();
    let o = alternation(rels.iter().copied());
    if o.is_empty() {
        return (o, full);
    }
    (
        [&b"("[..], &o, b")(\\.bash)?($|[^A-Za-z0-9._-])"].concat(),
        full,
    )
}

/// The tracked code outside tests/ that names one of `stubs`, outside a `#` comment; a Rust or JS
/// file by the grep alone.
fn stub_callers(repo: &Repo, stubs: &[&[u8]]) -> Vec<Vec<u8>> {
    let re = word_re(stubs.iter().copied(), true);
    let hits = repo
        .git(&[b"grep", b"-lIE", &re, b"--", b".", b":!tests/"])
        .unwrap_or_default();
    let mut callers = vec![];
    for f in records(&hits) {
        if [&b".rs"[..], b".js", b".mjs", b".ts"]
            .iter()
            .any(|e| f.ends_with(e))
        {
            callers.push(f.to_vec());
            continue;
        }
        let Some(text) = repo.read(f) else { continue };
        let by_ext = CODE_EXT.iter().any(|e| f.ends_with(e));
        if !by_ext && (basename(f).contains(&b'.') || !text.starts_with(b"#!")) {
            continue;
        }
        if word_hit(&uncomment(&text), stubs, true) {
            callers.push(f.to_vec());
        }
    }
    callers
}

/// One `[[:space:]]*(export[[:space:]]+)?NAME="$REPO_ROOT/<path>"` line's name and path.
fn alias_line(l: &[u8]) -> Option<(&[u8], &[u8])> {
    let i = l.iter().take_while(|c| blank(**c)).count();
    let at = |p: usize| {
        let s = &l[p..];
        let n = name_len(s)?;
        let mut r = s[n..].strip_prefix(b"=\"$")?;
        r = r.strip_prefix(b"{").unwrap_or(r);
        r = r.strip_prefix(b"REPO_ROOT")?;
        r = r.strip_prefix(b"}").unwrap_or(r);
        r = r.strip_prefix(b"/")?;
        let k = r.iter().take_while(|c| **c != b'"' && **c != b' ').count();
        (k > 0 && r.get(k) == Some(&b'"')).then(|| (&s[..n], &r[..k]))
    };
    after_word(l, i, b"export").and_then(at).or_else(|| at(i))
}

/// `VAR repo-path` for each `VAR="$REPO_ROOT/<path>"` line of `texts` (the
/// shared helpers, tests/helpers/*.bash), and one ERE for a use of any of those variables.
pub fn aliases(texts: &[Vec<u8>]) -> Vec<Var> {
    let mut lines = vec![];
    let mut names = vec![];
    for t in texts {
        for l in records(t) {
            if let Some((n, p)) = alias_line(l) {
                lines.push([n, b" ", p].concat());
                names.push(n);
            }
        }
    }
    let re = if names.is_empty() {
        vec![]
    } else {
        [&b"\\$\\{?("[..], &names.join(&b'|'), b")([^A-Za-z0-9_]|$)"].concat()
    };
    vec![
        ("_TEST_PICK_ALIASES", joined(&lines)),
        ("_TEST_PICK_ALIAS_RE", re),
    ]
}

/// The change [`expand`] reads, past its list of paths.
pub struct Change<'a> {
    /// `TEST_PICK_BASE`, the commit the change is read from; empty reads each lib whole.
    pub base: &'a [u8],
    /// `_TEST_PICK_HOT`, the fan-out past which a lib's change is followed one file out.
    pub hot: Option<i64>,
    /// `_TEST_PICK_ENTRY_RE`: a tool's entry point, `.local/src/<tool>/<tool>`.
    pub entry: &'a dyn Fn(&[u8]) -> bool,
    /// [`helpers`]' `_TEST_PICK_STUBS` and `_TEST_PICK_STUB_CALLERS`, one a line.
    pub stubs: &'a [u8],
    pub stub_callers: &'a [u8],
    /// [`Repo::joined`]'s lines.
    pub joined: &'a [u8],
    /// Each `.local/bin/<name>` symlink and the repo path it resolves to.
    pub links: &'a dyn Fn() -> Vec<(Vec<u8>, Vec<u8>)>,
}

/// The `V`, `A`, `N`, `F` and `R` lines of a [`close`] output.
#[derive(Default)]
struct Closed {
    v: Vec<(Vec<u8>, Vec<u8>)>,
    a: Vec<(Vec<u8>, Vec<u8>)>,
    n: Set,
    f: Set,
    r: Set,
}

impl Closed {
    fn read(out: &[u8]) -> Closed {
        let mut c = Closed::default();
        let pair = |r: &[u8]| {
            let i = r.iter().rposition(|x| *x == b'\t')?;
            Some((r[..i].to_vec(), r[i + 1..].to_vec()))
        };
        for l in records(out) {
            let (k, r) = (
                l.get(..2).unwrap_or_default(),
                l.get(2..).unwrap_or_default(),
            );
            match k {
                b"V " => c.v.extend(pair(r)),
                b"A " => c.a.extend(pair(r)),
                b"N " => drop(c.n.insert(r.to_vec())),
                b"F " => drop(c.f.insert(r.to_vec())),
                b"R " => drop(c.r.insert(r.to_vec())),
                _ => {}
            }
        }
        c
    }
}

/// The repo and the change [`expand`] reads, with the `.local/bin` links and each lib's fan-out
/// read once.
struct Ctx<'a> {
    repo: &'a Repo<'a>,
    c: &'a Change<'a>,
    links: OnceCell<Vec<(Vec<u8>, Vec<u8>)>>,
    fan: std::cell::RefCell<HashMap<Vec<u8>, Set>>,
}

impl Ctx<'_> {
    /// Every tracked file that sources one of `libs`, to any depth.
    fn fanout<'b>(&self, libs: impl IntoIterator<Item = &'b Vec<u8>>) -> Set {
        let libs: Vec<&Vec<u8>> = libs.into_iter().collect();
        if let [one] = libs[..] {
            if let Some(s) = self.fan.borrow().get(one) {
                return s.clone();
            }
            let s = self.repo.fanout(one, self.c.joined);
            self.fan.borrow_mut().insert(one.clone(), s.clone());
            return s;
        }
        self.repo.fanout(&joined(libs), self.c.joined)
    }

    /// The `.local/bin` symlinks to one of `paths`, when one is under `.local/src/`.
    fn links<'b>(&self, paths: impl IntoIterator<Item = &'b Vec<u8>>) -> Set {
        let paths: HashSet<&Vec<u8>> = paths.into_iter().collect();
        if !paths.iter().any(|p| p.starts_with(b".local/src/")) {
            return Set::new();
        }
        self.links
            .get_or_init(|| (self.c.links)())
            .iter()
            .filter(|(_, t)| paths.contains(t))
            .map(|(l, _)| l.clone())
            .collect()
    }

    /// The touched function names of lib `l`: its own diff's when the change lists it (`orig`),
    /// and for a stub's caller each function that names the stub. None, the whole file, when
    /// either reads it whole.
    fn lib_names(
        &self,
        l: &[u8],
        orig: &HashSet<&[u8]>,
        callers: &Set,
    ) -> Option<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        if orig.contains(l) {
            out.extend(touched_in(self.repo, self.c.base, l)?);
        }
        if callers.contains(l) {
            let text = self.repo.read(l)?;
            let words: Vec<&[u8]> = records(self.c.stubs);
            out.extend(naming(&text, &words)?);
        }
        Some(out)
    }
}

/// The change list with the scripts that source a changed lib added, to
/// any depth, plus each `.local/bin` link to a tool's entry among them, and a stub's callers
/// counted as changed (`_TEST_PICK_EXT`). Each lib whose diff names its touched functions is read
/// by function: only a sourcer that calls one (the closure's `R` lines) joins the list, and the
/// name of one that does not (`_TEST_PICK_COND_WORDS`) picks a test only when the test calls a
/// touched function itself (`_TEST_PICK_CALLS`). Those libs, less one whose top-level code runs a
/// touched function, are `_TEST_PICK_LIBS`. A tool's own lib followed to direct callers only names
/// the tool (`_TEST_PICK_OWN`). An entry read by function is judged by its verbs ([`verbs`]).
pub fn expand(repo: &Repo, c: &Change, changed: &[u8]) -> Vec<Var> {
    let x = Ctx {
        repo,
        c,
        links: OnceCell::new(),
        fan: Default::default(),
    };
    let orig: HashSet<&[u8]> = records(changed).into_iter().collect();
    let callers = set_of(c.stub_callers);
    let mut ext = set_of(changed);
    ext.extend(callers.iter().cloned());
    let list: Vec<Vec<u8>> = ext.iter().cloned().collect();
    let pkg = pkg_entries(repo, &list);
    ext.extend(x.links(&pkg));
    ext.extend(pkg);
    let mut l = read_libs(&x, &list, &orig, &callers);
    // Only a file a script sources is matched apart: one nothing outside tests/ sources runs as a
    // command, all of it.
    l.libs.retain(|f| {
        repo.sourcers(f, c.joined)
            .iter()
            .any(|s| !s.starts_with(b"tests/"))
    });
    let mut f = if l.names.is_empty() {
        Followed::default()
    } else {
        follow(&x, &mut l)
    };
    if !l.whole.is_empty() {
        f.whole.extend(x.fanout(&l.whole));
        f.hit.extend(f.whole.iter().cloned());
    }
    ext.extend(x.links(&f.hit));
    ext.extend(f.hit.iter().cloned());
    let chg = verb_entries(&f, &l.entries, &l.quiet, &mut ext);
    let vars = verbs(&x, &f.out, &chg, &l.quiet, &mut ext);
    let cond = cond_words(&x, &f.miss, &ext);
    let mut head = vec![
        ("_TEST_PICK_EXT", joined(&ext)),
        ("_TEST_PICK_COND_WORDS", cond),
        ("_TEST_PICK_CALLS", joined(&f.out.n)),
        ("_TEST_PICK_OWN", joined(&f.own)),
        ("_TEST_PICK_LIBS", joined(&l.libs)),
    ];
    head.extend(vars);
    head
}

/// A Python tool split into a package beside its entry: a change to a part is one to the entry,
/// `.local/src/<tool>/<tool>`, for each changed `.py` under `.local/src/<tool>/` whose entry reads.
fn pkg_entries(repo: &Repo, list: &[Vec<u8>]) -> Set {
    list.iter()
        .filter_map(|f| {
            let r = f.strip_prefix(b".local/src/")?;
            let i = r.iter().position(|c| *c == b'/').filter(|i| *i > 0)?;
            f.ends_with(b".py").then_some(())?;
            let e = [&b".local/src/"[..], &r[..i], b"/", &r[..i]].concat();
            repo.read(&e).map(|_| e)
        })
        .collect()
}

/// The changed bash libs and entries [`expand`] reads, sorted by how they read.
#[derive(Default)]
struct Libs {
    /// Each one read by function ([`Ctx::lib_names`]).
    libs: Vec<Vec<u8>>,
    /// Those with a touched function.
    funcs: Vec<Vec<u8>>,
    /// The entries among `libs`, and those with no touched function.
    entries: Vec<Vec<u8>>,
    quiet: Vec<Vec<u8>>,
    /// Each one read whole.
    whole: Vec<Vec<u8>>,
    /// Every touched function name.
    names: BTreeSet<String>,
}

/// Each `.sh` file of `list`, and each entry ([`Change::entry`]) that is a bash script, read by
/// function or whole.
fn read_libs(x: &Ctx, list: &[Vec<u8>], orig: &HashSet<&[u8]>, callers: &Set) -> Libs {
    let mut out = Libs::default();
    for l in read_lines(&joined(list)) {
        let sh = l.ends_with(b".sh");
        if l.is_empty() || !(sh || (x.c.entry)(l)) || !sh && !bash_entry(x.repo, l) {
            continue;
        }
        let Some(n) = x.lib_names(l, orig, callers) else {
            out.whole.push(l.to_vec());
            continue;
        };
        out.libs.push(l.to_vec());
        if !n.is_empty() {
            out.funcs.push(l.to_vec());
        }
        if !sh {
            out.entries.push(l.to_vec());
            if n.is_empty() {
                out.quiet.push(l.to_vec());
            }
        }
        out.names.extend(n);
    }
    out
}

/// What the call closure of the touched names reaches.
#[derive(Default)]
struct Followed {
    out: Closed,
    /// The sourcers that join the change, the ones that do not, and the tools named for theirs.
    hit: Set,
    /// Those of `hit` that join whole: they source a lib read whole, or one whose top-level code
    /// runs a touched name.
    whole: Set,
    miss: Set,
    own: Set,
}

/// The closure ([`close`]) of `l`'s touched names over the files that source its libs with a
/// touched function, and what they source; a lib whose top-level code runs a touched name (`F`)
/// leaves `l.libs` and its sourcers join whole.
fn follow(x: &Ctx, l: &mut Libs) -> Followed {
    let deps = x.fanout(&l.funcs);
    let mut scope: Set = l.funcs.iter().cloned().collect();
    scope.extend(deps.iter().cloned());
    let sourced = x.repo.sourced(&joined(&scope));
    scope.extend(sourced);
    let depth = x.repo.depth(&joined(&l.funcs), x.c.hot, x.c.joined);
    let out = Closed::read(&close(
        x.repo,
        &joined(&l.names),
        &joined(&scope),
        &joined(&l.funcs),
        depth.to_string().as_bytes(),
    ));
    let mut whole = Set::new();
    if !out.f.is_empty() {
        l.libs.retain(|f| !out.f.contains(f));
        let top = out.f.iter().cloned().chain(x.fanout(&out.f));
        whole.extend(top.filter(|f| deps.contains(f)));
    }
    let mut hit = whole.clone();
    hit.extend(out.r.iter().cloned());
    let own = if depth <= 1 {
        own_tools(&out.r)
    } else {
        Set::new()
    };
    let miss = deps.into_iter().filter(|d| !hit.contains(d)).collect();
    Followed {
        out,
        hit,
        whole,
        miss,
        own,
    }
}

/// The tools whose own lib (`.local/src/<tool>/lib/...`) is among `r`, `-` read as `_`.
fn own_tools(r: &Set) -> Set {
    r.iter()
        .filter_map(|r| {
            let t = r.strip_prefix(b".local/src/")?;
            let i = t.iter().position(|c| *c == b'/').filter(|i| *i > 0)?;
            t[i..].starts_with(b"/lib/").then(|| {
                t[..i]
                    .iter()
                    .map(|c| if *c == b'-' { b'_' } else { *c })
                    .collect()
            })
        })
        .collect()
}

/// `_TEST_PICK_COND_WORDS`: the basenames of the sourcers that missed (and their links) that are
/// not in the change, as one bounded ERE.
fn cond_words(x: &Ctx, miss: &Set, ext: &Set) -> Vec<u8> {
    if miss.is_empty() {
        return vec![];
    }
    let mut m = miss.clone();
    m.extend(x.links(miss));
    let bases: BTreeSet<&[u8]> = m
        .iter()
        .filter(|f| !ext.contains(*f))
        .map(|f| basename(f))
        .collect();
    word_re(bases, false)
}

/// `(^|[;&|({[:space:]])main[[:space:]]+"$@"` on a line of `text`: the file runs its main.
fn calls_main(text: &[u8]) -> bool {
    records(text).into_iter().any(|l| {
        let mut from = 0;
        while let Some(j) = find(&l[from..], b"main") {
            let k = from + j;
            from = k + 1;
            if k > 0 && !blank(l[k - 1]) && !b";&|({".contains(&l[k - 1]) {
                continue;
            }
            let r = &l[k + 4..];
            let b = r.iter().take_while(|c| blank(**c)).count();
            if b > 0 && r[b..].starts_with(b"\"$@\"") {
                return true;
            }
        }
        false
    })
}

/// The entries a test runs by verb. A dispatcher is a `case "${1:-}" in` in main or at the top
/// of a file: a touched name an arm reaches is a `V` line of the closure, and every plain label an
/// `A` line. An entry that sources such a file and calls its main, or holds the dispatcher, is run
/// for a touched name only by the verbs `V` names; `_TEST_PICK_VERB_NO` lists the other verbs
/// (`<entry> <verb>`, `<entry> *` for an entry no touched name reaches); `chg` is the changed
/// entries judged by verb ([`verb_entries`]). Sets `_TEST_PICK_VERB_ENT` (one alternation),
/// `_TEST_PICK_VERB_NAMES`, `_TEST_PICK_VERB_PARENTS` (`<name>\t<dir>`), `_TEST_PICK_VERB_CHG` (the
/// changed ones, space-padded) and `_TEST_PICK_VERB_GUARD` (1 when each is safe to source). Why: a
/// change to the one verb `record` of fleet-dispatch picked 99 of 112 fleet_dispatch files (ar-8506).
fn verbs(x: &Ctx, out: &Closed, chg: &[Vec<u8>], quiet: &[Vec<u8>], ext: &mut Set) -> Vec<Var> {
    let vfiles: Set = out.v.iter().map(|(f, _)| f.clone()).collect();
    let afiles: Set = out.a.iter().map(|(f, _)| f.clone()).collect();
    let mut v = Verbs::default();
    if vfiles.is_empty() && chg.is_empty() {
        return v.vars();
    }
    let mut all = vfiles.clone();
    all.extend(x.fanout(&vfiles));
    all.extend(chg.iter().cloned());
    let links = x.links(&all);
    all.extend(links);
    let ext_bases: HashSet<&[u8]> = ext.iter().map(|e| basename(e)).collect();
    (v.chg, v.guard) = (b" ".to_vec(), true);
    for e in &all {
        let base = basename(e);
        if base.contains(&b'.') || ext.contains(e) || ext_bases.contains(base) {
            continue;
        }
        let Some(text) = x.repo.read(e) else { continue };
        if !vfiles.contains(e) && !chg.contains(e) && !calls_main(&text) {
            continue;
        }
        let (va, aa) = dispatcher_verbs(x, out, &afiles, e);
        if quiet.contains(e) && va.is_empty() {
            v.no.insert([base, b" *"].concat());
        } else {
            v.no.extend(
                aa.iter()
                    .filter(|a| !va.contains(*a))
                    .map(|a| [base, b" ", a].concat()),
            );
        }
        v.ents.insert(base.to_vec());
        if chg.contains(e) {
            v.chg.extend_from_slice(base);
            v.chg.push(b' ');
        }
        if find(&text, b"BASH_SOURCE[0]}\" = \"$0\"").is_none() {
            v.guard = false;
        }
        v.par.insert([base, b"\t", basename(dirname(e))].concat());
    }
    v.vars()
}

/// The changed entries [`verbs`] judges by verb, each out of `ext`; every other entry joins `ext`.
/// A changed entry whose touched function no arm, top-level line or other function reaches stays a
/// changed path; one with no touched function is run by no verb, and one that joins whole (`whole`:
/// it sources a lib read whole) stays a changed path, run by every verb. Why: #6056 gave kept.sh a
/// top-level line and the fleet-bench entry a comment, the entry read as run by no verb, and
/// fleet_bench_kpi.bats, whose kpi reaches kept.sh, was not picked (ar-10272).
fn verb_entries(
    fw: &Followed,
    entries: &[Vec<u8>],
    quiet: &[Vec<u8>],
    ext: &mut Set,
) -> Vec<Vec<u8>> {
    let out = &fw.out;
    let by_verb =
        |e: &Vec<u8>| out.v.iter().any(|(f, _)| f == e) && !out.f.contains(e) && !out.r.contains(e);
    let (chg, rest): (Vec<Vec<u8>>, Vec<Vec<u8>>) = entries
        .iter()
        .cloned()
        .partition(|e| !fw.whole.contains(e) && (quiet.contains(e) || by_verb(e)));
    ext.extend(rest);
    for e in &chg {
        ext.remove(e);
    }
    chg
}

/// The verbs (`V`) and labels (`A`) of every dispatcher entry `e` shares a process with (the
/// file itself, or one whose sourcers include it): a verb is run when ANY dispatcher of the entry
/// reaches a touched name by it.
fn dispatcher_verbs(x: &Ctx, out: &Closed, afiles: &Set, e: &Vec<u8>) -> (Set, Set) {
    let of = |pairs: &[(Vec<u8>, Vec<u8>)], f: &Vec<u8>| -> Vec<Vec<u8>> {
        pairs
            .iter()
            .filter(|(g, v)| g == f && !v.is_empty())
            .map(|(_, v)| v.clone())
            .collect()
    };
    let (mut va, mut aa) = (Set::new(), Set::new());
    for f in afiles {
        if f != e && !x.fanout([f]).contains(e) {
            continue;
        }
        va.extend(of(&out.v, f));
        aa.extend(of(&out.a, f));
    }
    (va, aa)
}

/// The `_TEST_PICK_VERB_*` sets [`verbs`] builds.
#[derive(Default)]
struct Verbs {
    ents: Set,
    par: Set,
    no: Set,
    guard: bool,
    chg: Vec<u8>,
}

impl Verbs {
    /// Every one empty when no entry is judged by its verbs.
    fn vars(self) -> Vec<Var> {
        let none = self.ents.is_empty();
        let or_none = |v: Vec<u8>| if none { vec![] } else { v };
        vec![
            (
                "_TEST_PICK_VERB_ENT",
                alternation(self.ents.iter().map(Vec::as_slice)),
            ),
            ("_TEST_PICK_VERB_NAMES", joined(&self.ents)),
            ("_TEST_PICK_VERB_PARENTS", joined(&self.par)),
            ("_TEST_PICK_VERB_NO", or_none(joined(&self.no))),
            (
                "_TEST_PICK_VERB_GUARD",
                or_none(if self.guard { b"1".to_vec() } else { vec![] }),
            ),
            ("_TEST_PICK_VERB_CHG", or_none(self.chg)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::super::graph::fixture;
    use super::*;

    fn s(v: &[u8]) -> &str {
        std::str::from_utf8(v).unwrap()
    }

    fn get<'a>(vars: &'a [Var], k: &str) -> &'a str {
        s(&vars.iter().find(|(n, _)| *n == k).unwrap().1)
    }

    #[test]
    fn shell_quotes_every_value() {
        let v = vec![("A", b"x'y\nz".to_vec()), ("B", vec![])];
        assert_eq!(s(&shell(&v)), "A='x'\\''y\nz'\nB=''\n");
    }

    #[test]
    fn word_re_escapes_and_bounds_and_word_hit_matches_it() {
        assert_eq!(
            s(&word_re([&b"a.sh"[..], b"", b"b"], false)),
            "(^|[^A-Za-z0-9_-])(a\\.sh|b)($|[^A-Za-z0-9_-])"
        );
        assert_eq!(
            s(&word_re([&b"x"[..]], true)),
            "(^|[^A-Za-z0-9._-])(x)($|[^A-Za-z0-9._-])"
        );
        assert_eq!(word_re(Vec::<&[u8]>::new(), true), b"");
        assert!(word_hit(b"run x-y\nx", &[b"x"], false));
        assert!(!word_hit(b"run x-y", &[b"x"], false));
        assert!(word_hit(b"a.x", &[b"x"], false));
        assert!(!word_hit(b"a.x", &[b"x"], true));
        // Every occurrence is tried, as an ERE scan does: the second x is bounded.
        assert!(word_hit(b"xx x", &[b"x"], true));
    }

    #[test]
    fn bash_entry_reads_the_shebang() {
        let git = |_: &[&[u8]]| None;
        let read = |f: &[u8]| match f {
            b"a" => Some(b"#!/usr/bin/env bash\nx".to_vec()),
            b"b" => Some(b"#!/bin/sh".to_vec()),
            b"c" => Some(b"#!/usr/bin/env python3\n".to_vec()),
            b"d" => Some(b"#!/bin/bashful\n".to_vec()),
            _ => None,
        };
        let r = Repo::new(&git, &read);
        assert!(bash_entry(&r, b"a"));
        assert!(bash_entry(&r, b"b"));
        assert!(!bash_entry(&r, b"c"));
        assert!(!bash_entry(&r, b"d"));
        assert!(!bash_entry(&r, b"none"));
    }

    #[test]
    fn names_splits_words_shared_paths_fixtures_and_hops() {
        let git = |a: &[&[u8]]| {
            (a == [&b"ls-files"[..]]).then(|| {
                b"a/README.md\nb/README.md\n.local/bin/tool\ntests/x/README.md\nc/lib.sh\n".to_vec()
            })
        };
        let read = |_: &[u8]| None;
        let r = Repo::new(&git, &read);
        let v = names(
            &r,
            b"a/README.md\n.local/bin/tool\nc/lib.sh\ntests/fixtures/comms/x.txt\n",
            b"c/lib.sh",
        );
        assert_eq!(get(&v, "_TEST_PICK_BARE"), "tool");
        assert_eq!(
            get(&v, "_TEST_PICK_WORDS"),
            "(^|[^A-Za-z0-9_-])(lib\\.sh|tool|x\\.txt)($|[^A-Za-z0-9_-])"
        );
        assert_eq!(
            get(&v, "_TEST_PICK_PARENTS"),
            "lib.sh\tc\ntool\tbin\nx.txt\tcomms"
        );
        assert_eq!(get(&v, "_TEST_PICK_PATHS"), "a/README.md");
        assert_eq!(get(&v, "_TEST_PICK_PATHS_RE"), "a/README\\.md");
        assert_eq!(
            get(&v, "_TEST_PICK_SHARED_FILES"),
            "a/README.md\nb/README.md\ntests/x/README.md"
        );
        assert_eq!(
            get(&v, "_TEST_PICK_FIXTURES"),
            "(fixtures/|sandbox_init[[:space:]]+)(comms)($|[^A-Za-z0-9._-])"
        );
        assert_eq!(
            get(&v, "_TEST_PICK_HOP"),
            "(^|[^A-Za-z0-9._-])(\\.local/bin/tool|a/README\\.md|tests/fixtures/comms/x\\.txt)($|[^A-Za-z0-9._-])"
        );
        assert_eq!(
            get(&v, "_TEST_PICK_HOP_LIB"),
            "(^|[^A-Za-z0-9._-])(c/lib\\.sh)($|[^A-Za-z0-9._-])"
        );
    }

    #[test]
    fn helpers_reach_through_helpers_and_stub_aliases() {
        let files: &[(&str, &str)] = &[
            ("tests/helpers/sandbox.bash", ". \"$DIR/panel.bash\"\n"),
            ("tests/helpers/fleet.bash", "ss_stub() {\n  stub schedules-sync x\n}\nss_answer() { ss_stub; }\n# gh in a comment\n"),
            ("tests/helpers/other.bash", "x() { :; }\n"),
            ("lib/run.sh", "# schedules-sync\nschedules-sync go\n"),
            ("lib/note.sh", "# schedules-sync only here\n"),
            ("src/a.rs", "\"schedules-sync\""),
        ];
        let git = |a: &[&[u8]]| {
            let o = match a {
                [b"ls-files", b"tests/helpers/*.bash"] => "tests/helpers/fleet.bash\ntests/helpers/other.bash\ntests/helpers/sandbox.bash\n",
                [b"grep", ..] => "lib/note.sh\nlib/run.sh\nsrc/a.rs\n",
                _ => return None,
            };
            Some(o.as_bytes().to_vec())
        };
        let read = |f: &[u8]| {
            files
                .iter()
                .find(|(p, _)| p.as_bytes() == f)
                .map(|(_, t)| t.as_bytes().to_vec())
        };
        let r = Repo::new(&git, &read);
        let harness = |f: &[u8]| f == b"tests/helpers/sandbox.bash";
        let v = helpers(
            &r,
            b"tests/helpers/panel.bash\ntests/helpers/stubs/schedules-sync\n",
            &harness,
        );
        assert_eq!(get(&v, "_TEST_PICK_HELPER_FULL"), "1");
        assert_eq!(
            get(&v, "_TEST_PICK_HELPER_RE"),
            "(helpers/panel)(\\.bash)?($|[^A-Za-z0-9._-])"
        );
        assert_eq!(get(&v, "_TEST_PICK_STUBS"), "schedules-sync");
        assert_eq!(
            get(&v, "_TEST_PICK_STUB_RE"),
            "(^|[^A-Za-z0-9._-])(schedules-sync|ss_answer|ss_stub)($|[^A-Za-z0-9._-])"
        );
        assert_eq!(get(&v, "_TEST_PICK_STUB_CALLERS"), "lib/run.sh\nsrc/a.rs");
        let none = helpers(&r, b"lib/x.sh\n", &harness);
        assert_eq!(shell(&none), b"_TEST_PICK_HELPER_RE=''\n_TEST_PICK_STUB_RE=''\n_TEST_PICK_STUBS=''\n_TEST_PICK_STUB_CALLERS=''\n_TEST_PICK_HELPER_FULL=''\n");
    }

    #[test]
    fn aliases_read_repo_root_assignments() {
        let t = b"AGENT_ASK=\"$REPO_ROOT/.local/bin/agent-ask\"\n  export FD=\"${REPO_ROOT}/.local/bin/fleet-dispatch\" # x\nX=\"$HOME/y\"\nY=\"$REPO_ROOT/a b\"\n".to_vec();
        let v = aliases(&[t]);
        assert_eq!(
            get(&v, "_TEST_PICK_ALIASES"),
            "AGENT_ASK .local/bin/agent-ask\nFD .local/bin/fleet-dispatch"
        );
        assert_eq!(
            get(&v, "_TEST_PICK_ALIAS_RE"),
            "\\$\\{?(AGENT_ASK|FD)([^A-Za-z0-9_]|$)"
        );
        assert_eq!(
            shell(&aliases(&[])),
            b"_TEST_PICK_ALIASES=''\n_TEST_PICK_ALIAS_RE=''\n"
        );
    }

    #[test]
    fn calls_main_needs_a_separator_and_the_args() {
        assert!(calls_main(b"x\nmain \"$@\"\n"));
        assert!(calls_main(b"[ x ] && main  \"$@\""));
        assert!(!calls_main(b"domain \"$@\""));
        assert!(!calls_main(b"main\"$@\""));
    }

    /// The graph's fixture repo: a.main.sh's dispatcher runs settle (go) and y_fn (stop, halt).
    #[test]
    fn expand_reads_a_lib_whole_without_a_base_and_by_function_with_one() {
        let entry = |_: &[u8]| false;
        let links = Vec::new;
        let r = Repo::new(&fixture::git, &fixture::read);
        let j = r.joined();
        let c = Change {
            base: b"",
            hot: Some(40),
            entry: &entry,
            stubs: b"",
            stub_callers: b"",
            joined: &j,
            links: &links,
        };
        // No base: the lib is read whole, and every file that sources it, to any depth, is changed.
        let v = expand(&r, &c, b"a/lib/x.sh");
        assert_eq!(get(&v, "_TEST_PICK_EXT"), "a/lib/x.sh\na/main.sh");
        assert_eq!(get(&v, "_TEST_PICK_LIBS"), "");
        assert_eq!(get(&v, "_TEST_PICK_CALLS"), "");
        assert_eq!(get(&v, "_TEST_PICK_VERB_ENT"), "");
    }

    /// The fixture at a base where y.sh's y_fn read otherwise: only that function is touched.
    fn git_at_base(args: &[&[u8]]) -> Option<Vec<u8>> {
        match args {
            [b"show", b"B:a/lib/y.sh"] => Some(b"y_fn() { echo old; }\n# . ./lib/w.sh\n".to_vec()),
            [b"show", b"HEAD:a/lib/y.sh"] => fixture::read(b"a/lib/y.sh"),
            [b"diff", .., b"a/lib/y.sh"] => Some(
                b"--- a/a/lib/y.sh\n+++ b/a/lib/y.sh\n@@ -1 +1 @@\n-y_fn() { echo old; }\n+y_fn() { echo y; }\n"
                    .to_vec(),
            ),
            _ => fixture::git(args),
        }
    }

    #[test]
    fn expand_reads_a_lib_by_function_with_a_base() {
        let entry = |_: &[u8]| false;
        let links = Vec::new;
        let r = Repo::new(&git_at_base, &fixture::read);
        let j = r.joined();
        let c = Change {
            base: b"B",
            hot: Some(40),
            entry: &entry,
            stubs: b"",
            stub_callers: b"",
            joined: &j,
            links: &links,
        };
        let v = expand(&r, &c, b"a/lib/y.sh");
        assert_eq!(get(&v, "_TEST_PICK_CALLS"), "y_fn");
        assert_eq!(get(&v, "_TEST_PICK_LIBS"), "a/lib/y.sh");
        assert_eq!(get(&v, "_TEST_PICK_EXT"), "a/lib/y.sh\na/main.sh");
        assert_eq!(get(&v, "_TEST_PICK_COND_WORDS"), "");
    }
}
