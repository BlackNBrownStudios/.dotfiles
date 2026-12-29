//! The test picker's source graph: which tracked `.sh` files a shell file's source lines name
//! ([`Repo::edges`], to any depth [`Repo::sourced`]) and which files source a lib
//! ([`Repo::sourcers`], to any depth [`Repo::fanout`]). A source line is an uncommented `. <path>`,
//! `source <path>` or `lazy_lib <paths>` after a command separator ([`sources`]), read as
//! [`srclines`] joins and expands it. Many libs share a basename (settle.sh, core.sh and item.sh are
//! each in two or more tool folders), so the name alone is not the file: [`tail`] is the literal
//! path a line gives for it, and [`Repo::resolve`] maps that to the tracked files it can be, the
//! ones in the sourcer's own tree first. agent-queue's `. "$SPLIT_DIR/lib/core.sh"` is its own
//! lib/core.sh, not fleet-dispatch's: read by basename, a one-function change to fleet-dispatch's
//! settle.sh pulled agent-queue (which sourced a settle.sh of its own then) and the 30 libs it
//! sources into the call closure, and #4622 picked 173 of 338 unit files (ar-7619). Bytes, and sets in byte order.

use super::{blank, records, sep_before, uncomment};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};

/// `git -C <repo> <args>`'s stdout, None when it fails (a grep with no match too).
pub type Git<'a> = &'a dyn Fn(&[&[u8]]) -> Option<Vec<u8>>;
/// A path under the repo read as `[ -f "$repo/$f" ]` and `<"$repo/$f"` do, None when it is no file.
pub type Read<'a> = &'a dyn Fn(&[u8]) -> Option<Vec<u8>>;

/// A path character: `[A-Za-z0-9_./-]`.
fn path_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"_./-".contains(&c)
}

/// A path or quoted-variable character, as a `{a,b}` group's neighbours are: `[A-Za-z0-9_./"$-]`.
fn word_byte(c: u8) -> bool {
    path_byte(c) || c == b'"' || c == b'$'
}

/// A file name character: `[A-Za-z0-9_.-]`.
pub(crate) fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"_.-".contains(&c)
}

/// What a command word can follow: a blank or `;&|({`, or the line start.
const CMD_SEP: &[u8] = b";&|({";

/// The lines of a `read -r` loop: each record less its leading and trailing blanks and tabs.
pub fn read_lines(text: &[u8]) -> Vec<&[u8]> {
    records(text)
        .into_iter()
        .map(|l| {
            let a = l.iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
            let b = l[a..]
                .iter()
                .rev()
                .take_while(|c| matches!(c, b' ' | b'\t'))
                .count();
            &l[a..l.len() - b]
        })
        .collect()
}

/// The part of a path after its last `/`.
pub(crate) fn basename(p: &[u8]) -> &[u8] {
    p.iter()
        .rposition(|c| *c == b'/')
        .map_or(p, |i| &p[i + 1..])
}

/// The lines of `text` as a source line is read: a line ending in `\` joined to the next (with a
/// blank), and each `{a,b}` group expanded with the path and quoted-variable characters around it:
/// `lazy_lib "$D"/lib/{add,set}.sh \` names lib/add.sh and lib/set.sh, on one line with lazy_lib.
/// With `only` just the lines it changed; a continuation open at the end is printed as it stands.
pub fn srclines(text: &[u8], only: bool) -> Vec<u8> {
    let mut out = vec![];
    let mut acc: Vec<u8> = vec![];
    for r in records(text) {
        if let Some(head) = r.strip_suffix(b"\\") {
            acc.extend_from_slice(head);
            acc.push(b' ');
            continue;
        }
        let mut ch = !acc.is_empty();
        let mut line = std::mem::take(&mut acc);
        line.extend_from_slice(r);
        while expand(&mut line) {
            ch = true;
        }
        if ch || !only {
            out.extend_from_slice(&line);
            out.push(b'\n');
        }
    }
    if !acc.is_empty() {
        out.extend_from_slice(&acc);
        out.push(b'\n');
    }
    out
}

/// Expands the first `{a,b}` group of `line` (`<pre>{a,b}<suf>` to `<pre>a<suf> <pre>b<suf>`), the
/// leftmost match of `[A-Za-z0-9_./"$-]*\{[A-Za-z0-9_./-]*(,[A-Za-z0-9_./-]*)+\}[A-Za-z0-9_./"$-]*`.
fn expand(line: &mut Vec<u8>) -> bool {
    let n = line.len();
    for b in (0..n).filter(|i| line[*i] == b'{') {
        let mut c = b + 1;
        while c < n && (path_byte(line[c]) || line[c] == b',') {
            c += 1;
        }
        if c == n || line[c] != b'}' || !line[b + 1..c].contains(&b',') {
            continue;
        }
        let mut s = b;
        while s > 0 && word_byte(line[s - 1]) {
            s -= 1;
        }
        let mut e = c + 1;
        while e < n && word_byte(line[e]) {
            e += 1;
        }
        let mut new = line[..s].to_vec();
        for (i, piece) in line[b + 1..c].split(|x| *x == b',').enumerate() {
            if i > 0 {
                new.push(b' ');
            }
            new.extend_from_slice(&line[s..b]);
            new.extend_from_slice(piece);
            new.extend_from_slice(&line[c + 1..e]);
        }
        new.extend_from_slice(&line[e..]);
        *line = new;
        return true;
    }
    false
}

/// `(^|[[:space:];&|({])(\.|source|lazy_lib)[[:space:]]`: a line that sources a file. `lazy_lib`
/// is agent-queue's core.sh, which sources each of its paths on first call. Why: #5967 made
/// agent-queue load its verb libs through lazy_lib, and #6143's change to it picked no
/// phase_close.bats (ar-10305).
pub fn sources(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        sep_before(s, i, CMD_SEP)
            && [&b"."[..], b"source", b"lazy_lib"]
                .iter()
                .any(|w| s[i..].starts_with(w) && s.get(i + w.len()).is_some_and(|c| blank(*c)))
    })
}

/// `(^|[[:space:];&|({])(\.|source)[[:space:]]+"?\$\{?[A-Za-z_]`: a line that sources the value of a
/// variable (`. "$VAR"`).
fn sources_var(s: &[u8]) -> bool {
    (0..s.len()).any(|i| {
        if !sep_before(s, i, CMD_SEP) {
            return false;
        }
        let Some(w) = [&b"."[..], b"source"]
            .into_iter()
            .find(|w| s[i..].starts_with(w))
        else {
            return false;
        };
        let mut j = i + w.len();
        let k = j;
        while j < s.len() && blank(s[j]) {
            j += 1;
        }
        if j == k {
            return false;
        }
        j += usize::from(s.get(j) == Some(&b'"'));
        if s.get(j) != Some(&b'$') {
            return false;
        }
        j += 1;
        j += usize::from(s.get(j) == Some(&b'{'));
        s.get(j)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    })
}

/// `^[[:space:]]*((export|local|readonly|declare)[[:space:]]+(-[A-Za-z]+[[:space:]]+)?)?[A-Za-z_][A-Za-z0-9_]*=`:
/// a line that assigns a variable, `VAR="${VAR:-<path>}"`.
fn assigns(s: &[u8]) -> bool {
    let skip = |mut i: usize| {
        while i < s.len() && blank(s[i]) {
            i += 1;
        }
        i
    };
    let ident_eq = |i: usize| {
        if !s
            .get(i)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            return false;
        }
        let k = s[i..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
            .count();
        s.get(i + k) == Some(&b'=')
    };
    let i = skip(0);
    if ident_eq(i) {
        return true;
    }
    let Some(w) = [&b"export"[..], b"local", b"readonly", b"declare"]
        .into_iter()
        .find(|w| s[i..].starts_with(w))
    else {
        return false;
    };
    let j = skip(i + w.len());
    if j == i + w.len() {
        return false;
    }
    if ident_eq(j) {
        return true;
    }
    if s.get(j) != Some(&b'-') {
        return false;
    }
    let l = s[j + 1..]
        .iter()
        .take_while(|c| c.is_ascii_alphabetic())
        .count();
    let k = skip(j + 1 + l);
    l > 0 && k > j + 1 + l && ident_eq(k)
}

/// The literal path line `u` gives for the name at `k` (`len` bytes): the run of path characters
/// before it, less a leading variable (`$SPLIT_DIR/`, `${D}/`), a leading `/` or `./`, and
/// everything up to a `../`.
pub fn tail(u: &[u8], k: usize, len: usize) -> Vec<u8> {
    let mut s = k;
    while s > 0 && path_byte(u[s - 1]) {
        s -= 1;
    }
    let mut t = &u[s..k + len];
    if s > 0 && matches!(u[s - 1], b'$' | b'{') {
        t = match t.iter().position(|c| *c == b'/') {
            Some(i) => &t[i + 1..],
            None => &u[k..k + len],
        };
    }
    if let Some(i) = t.windows(3).rposition(|w| w == b"../") {
        t = &t[i + 3..];
    }
    while let Some(r) = t.strip_prefix(b"/") {
        t = r;
    }
    while let Some(r) = t.strip_prefix(b"./") {
        t = r;
    }
    t.to_vec()
}

/// The tails of the `.sh` names on source line `line`: each `[A-Za-z0-9_.-]+\.sh` a non-name
/// character ends, the longest at the leftmost start.
fn sh_tails(line: &[u8]) -> Vec<Vec<u8>> {
    let mut u = vec![b' '];
    u.extend_from_slice(line);
    u.push(b' ');
    let mut out = vec![];
    let mut off = 0;
    while off < u.len() {
        if !name_byte(u[off]) {
            off += 1;
            continue;
        }
        let mut e = off;
        while e < u.len() && name_byte(u[e]) {
            e += 1;
        }
        // The last `.sh` in the run that leaves a name byte before it.
        let Some(q) = (off + 1..e.saturating_sub(2))
            .rev()
            .find(|q| &u[*q..*q + 3] == b".sh")
        else {
            off = e;
            continue;
        };
        if q + 3 == e {
            out.push(tail(&u, off, q + 3 - off));
        }
        off = q + 3;
    }
    out
}

/// A set, one a line.
pub fn set_lines(set: &BTreeSet<Vec<u8>>) -> Vec<u8> {
    let mut out = vec![];
    for x in set {
        out.extend_from_slice(x);
        out.push(b'\n');
    }
    out
}

/// The tree a file sits in: its tool folder (`.local/src/<tool>/`), else its directory, else "".
fn tree(f: &[u8]) -> &[u8] {
    if let Some(r) = f.strip_prefix(b".local/src/") {
        if let Some(i) = r.iter().position(|c| *c == b'/').filter(|i| *i > 0) {
            return &f[..11 + i + 1];
        }
    }
    f.iter()
        .rposition(|c| *c == b'/')
        .map_or(&f[..0], |i| &f[..=i])
}

/// The repo the graph reads, through `git` and `read`, with the tracked `.sh` files and the files
/// that source a variable read once.
pub struct Repo<'a> {
    git: Git<'a>,
    read: Read<'a>,
    by: OnceCell<HashMap<Vec<u8>, Vec<Vec<u8>>>>,
    vsrc: OnceCell<HashSet<Vec<u8>>>,
}

impl<'a> Repo<'a> {
    pub fn new(git: Git<'a>, read: Read<'a>) -> Self {
        Repo {
            git,
            read,
            by: OnceCell::new(),
            vsrc: OnceCell::new(),
        }
    }

    /// The text of tracked or untracked file `f` of the repo, None when it is no regular file.
    pub fn read(&self, f: &[u8]) -> Option<Vec<u8>> {
        (self.read)(f)
    }

    /// `git <args>`'s stdout in the repo, None when it fails.
    pub fn git(&self, args: &[&[u8]]) -> Option<Vec<u8>> {
        (self.git)(args)
    }

    pub(crate) fn git_lines(&self, args: &[&[u8]]) -> Vec<Vec<u8>> {
        let out = self.git(args).unwrap_or_default();
        records(&out).into_iter().map(<[u8]>::to_vec).collect()
    }

    /// The tracked `.sh` files by basename, in `git ls-files` order.
    fn by_base(&self) -> &HashMap<Vec<u8>, Vec<Vec<u8>>> {
        self.by.get_or_init(|| {
            let mut by: HashMap<Vec<u8>, Vec<Vec<u8>>> = HashMap::new();
            for f in self.git_lines(&[b"ls-files", b"--", b"*.sh"]) {
                by.entry(basename(&f).to_vec()).or_default().push(f);
            }
            by
        })
    }

    /// `(<sourcer>, <tail>)` pairs to `(<sourcer>, <file>)`, each tracked .sh file the tail can name:
    /// the ones whose path ends in the tail (every one of its basename when none does), narrowed to
    /// the ones in the sourcer's own tree when any is there. A tail that names files outside the
    /// sourcer's tree keeps them all.
    pub fn resolve(&self, pairs: &[(Vec<u8>, Vec<u8>)]) -> BTreeSet<(Vec<u8>, Vec<u8>)> {
        let mut out = BTreeSet::new();
        for (from, t) in pairs {
            let Some(cands) = self.by_base().get(basename(t)) else {
                continue;
            };
            let ends = |c: &Vec<u8>| {
                c == t || (c.len() > t.len() && c.ends_with(t) && c[c.len() - t.len() - 1] == b'/')
            };
            let mut keep: Vec<&Vec<u8>> = cands.iter().filter(|c| ends(c)).collect();
            if keep.is_empty() {
                keep = cands.iter().collect();
            }
            let own = tree(from);
            let o = !own.is_empty() && keep.iter().any(|c| c.starts_with(own));
            for c in keep {
                if !o || c.starts_with(own) {
                    out.insert((from.clone(), c.clone()));
                }
            }
        }
        out
    }

    /// `(<file>, <sourced file>)` for each tracked .sh file a source line of one of `files` (one a
    /// line) names, one level.
    pub fn edges(&self, files: &[u8]) -> BTreeSet<(Vec<u8>, Vec<u8>)> {
        let mut pairs = vec![];
        for f in read_lines(files) {
            let Some(text) = (self.read)(f) else { continue };
            for line in records(&srclines(&uncomment(&text), false)) {
                if sources(line) {
                    pairs.extend(sh_tails(line).into_iter().map(|t| (f.to_vec(), t)));
                }
            }
        }
        self.resolve(&pairs)
    }

    /// The tracked .sh files a source line of one of `files` names, and the ones those name, to any
    /// depth: a function of a file two sources away still shares the process. A file sourced
    /// through a variable or a glob is not seen.
    pub fn sourced(&self, files: &[u8]) -> BTreeSet<Vec<u8>> {
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        let mut out = BTreeSet::new();
        let mut new = files.to_vec();
        while !new.is_empty() {
            seen.extend(records(&new).into_iter().map(<[u8]>::to_vec));
            let next: BTreeSet<Vec<u8>> = self.edges(&new).into_iter().map(|(_, t)| t).collect();
            if next.is_empty() {
                break;
            }
            out.extend(next.iter().cloned());
            let next: BTreeSet<Vec<u8>> = next.into_iter().filter(|t| !seen.contains(t)).collect();
            new = set_lines(&next);
            new.pop();
        }
        out
    }

    /// The files that source the value of a variable (`. "$VAR"`), for the join in [`Repo::sourcers`].
    fn var_sourcers(&self) -> &HashSet<Vec<u8>> {
        self.vsrc.get_or_init(|| {
            let lines = self.git_lines(&[b"grep", b"-nIE", br#"(\.|source)[[:space:]]+"?\$"#]);
            lines
                .iter()
                .filter_map(|l| {
                    let (f, t) = grep_line(l);
                    (!comment_led(t) && sources_var(t)).then(|| f.to_vec())
                })
                .collect()
        })
    }
}

/// A `<file>:<n>:<text>` grep line split to its file and text.
fn grep_line(l: &[u8]) -> (&[u8], &[u8]) {
    let mut it = l.splitn(3, |c| *c == b':');
    let f = it.next().unwrap_or_default();
    it.next();
    (f, it.next().unwrap_or_default())
}

/// `^[[:space:]]*#`.
fn comment_led(s: &[u8]) -> bool {
    s.iter().find(|c| !blank(**c)) == Some(&b'#')
}

/// A source line's name of one of `names` in `t`, each occurrence bounded by a non-name character
/// on both sides: its tails.
fn name_tails(t: &[u8], names: &BTreeSet<&[u8]>) -> Vec<Vec<u8>> {
    let mut u = vec![b' '];
    u.extend_from_slice(t);
    u.push(b' ');
    let mut out = vec![];
    for n in names {
        let mut from = 0;
        while let Some(j) = find(&u[from..], n) {
            let k = from + j;
            if k > 0 && !name_byte(u[k - 1]) && !u.get(k + n.len()).is_some_and(|c| name_byte(*c)) {
                out.push(tail(&u, k, n.len()));
            }
            from = k + 1;
        }
    }
    out
}

/// The first index of `n` in `s`, as `str::find` reads it: an empty needle at 0. The one copy, fleet's
/// judge_eval and dispatch ladder call it too.
pub fn find(s: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() {
        return Some(0);
    }
    s.windows(n.len()).position(|w| w == n)
}

impl Repo<'_> {
    /// The tracked files with an uncommented source line that names one of `libs` (lib paths, one
    /// a line), its basename bounded by a non-name character on both sides, or with an assignment
    /// that names one, `VAR="${VAR:-<path>}"`, and a source line of a variable, `. "$VAR"`: mkt and
    /// project-timeline source project-name.sh that way, event-catalogue through a second variable,
    /// and a test hands them the lib through VAR (fleet::test_pick's unpoint). `joined` is
    /// [`Repo::joined`]'s lines, the source lines a grep of a basename cannot find.
    pub fn sourcers(&self, libs: &[u8], joined: &[u8]) -> BTreeSet<Vec<u8>> {
        let mut args: Vec<&[u8]> = vec![b"grep", b"-nIF"];
        for l in read_lines(libs).into_iter().filter(|l| !l.is_empty()) {
            args.push(b"-e");
            args.push(basename(l));
        }
        if args.len() == 2 {
            return BTreeSet::new();
        }
        let names: BTreeSet<&[u8]> = records(libs)
            .into_iter()
            .map(basename)
            .filter(|n| !n.is_empty())
            .collect();
        let hits = (self.git)(&args).unwrap_or_default();
        let mut pairs = vec![];
        for l in records(&hits).into_iter().chain(records(joined)) {
            let (f, t) = grep_line(l);
            if comment_led(t) || !(sources(t) || assigns(t) && self.var_sourcers().contains(f)) {
                continue;
            }
            pairs.extend(name_tails(t, &names).into_iter().map(|t| (f.to_vec(), t)));
        }
        let want: HashSet<&[u8]> = records(libs).into_iter().collect();
        self.resolve(&pairs)
            .into_iter()
            .filter(|(_, t)| want.contains(&t[..]))
            .map(|(f, _)| f)
            .collect()
    }

    /// `<file>:0:<line>` lines for each source line ([`srclines`]) of the tracked files that
    /// continue one with `\` or name a `{a,b}.sh` group, which a grep of a lib's basename cannot
    /// find. The picker reads it once and hands it to [`Repo::sourcers`].
    pub fn joined(&self) -> Vec<u8> {
        let src = br"(^|[[:space:];&|({])(\.|source|lazy_lib)[[:space:]]";
        let group = br"\{[A-Za-z0-9_./-]*,[A-Za-z0-9_.,/-]*\}[A-Za-z0-9_./-]*\.sh";
        let args: [&[u8]; 11] = [
            b"grep", b"-lIE", b"(", b"-e", br"\\$", b"--and", b"-e", src, b")", b"--or", b"-e",
        ];
        let mut args = args.to_vec();
        args.push(group);
        let mut out = vec![];
        for f in self.git_lines(&args) {
            let Some(text) = (self.read)(&f) else {
                continue;
            };
            for line in records(&srclines(&uncomment(&text), true)) {
                if sources(line) {
                    out.extend_from_slice(&f);
                    out.extend_from_slice(b":0:");
                    out.extend_from_slice(line);
                    out.push(b'\n');
                }
            }
        }
        out
    }

    /// Every tracked file that sources one of `libs`, to any depth.
    pub fn fanout(&self, libs: &[u8], joined: &[u8]) -> BTreeSet<Vec<u8>> {
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        let mut out = BTreeSet::new();
        let mut new: BTreeSet<Vec<u8>> = records(libs)
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(<[u8]>::to_vec)
            .collect();
        while !new.is_empty() {
            seen.extend(new.iter().cloned());
            let mut text = set_lines(&new);
            text.pop();
            let found = self.sourcers(&text, joined);
            // The next round: dependents that are libs themselves and were not looked up yet.
            new = found
                .iter()
                .filter(|f| f.ends_with(b".sh") && !seen.contains(*f))
                .cloned()
                .collect();
            out.extend(found);
        }
        out
    }

    /// 1 when every one of `libs` is sourced by more than `hot` files, so a change to it is
    /// followed to its direct callers only; else 99, no limit. One small lib in the change keeps
    /// the whole closure (ar-8039). `hot` None (not a number) reads as 99, as bash's `-gt` fails.
    pub fn depth(&self, libs: &[u8], hot: Option<i64>, joined: &[u8]) -> u32 {
        for l in read_lines(libs).into_iter().filter(|l| !l.is_empty()) {
            let n = self.fanout(l, joined).len() as i64;
            if !hot.is_some_and(|h| n > h) {
                return 99;
            }
        }
        1
    }
}

/// A small repo for the graph's and the closure's tests: two tool trees with a settle.sh each, a
/// dispatcher, a `{x,y}` group and a `\` continuation. The expected values are what the awk
/// readers this replaced printed for it.
#[cfg(test)]
pub(crate) mod fixture {
    pub const FILES: &[(&str, &str)] = &[
        (
            "a/main.sh",
            "#!/bin/bash\n. \"$DIR/lib/settle.sh\"\nsource \"$DIR\"/lib/{x,y}.sh\nlazy_lib \\\n  \"$DIR\"/lib/w.sh\nmain() {\n  case \"${1:-}\" in\n    go) settle ;;\n    stop|halt) y_fn ;;\n    *) echo no ;;\n  esac\n}\nmain \"$@\"\n",
        ),
        ("a/lib/settle.sh", "settle() { x_fn; }\n"),
        ("a/lib/w.sh", "w_fn() { :; }\n"),
        ("a/lib/x.sh", "x_fn() { echo x; }\n"),
        ("a/lib/y.sh", "y_fn() { echo y; }\n# . ./lib/w.sh\n"),
        ("b/lib/settle.sh", "settle() { :; }\n"),
        ("b/run.sh", ". ../a/lib/settle.sh\nb_fn() { settle; }\n"),
    ];

    pub fn read(f: &[u8]) -> Option<Vec<u8>> {
        FILES
            .iter()
            .find(|(p, _)| p.as_bytes() == f)
            .map(|(_, t)| t.as_bytes().to_vec())
    }

    /// The git calls the graph makes: `ls-files -- *.sh`, `grep -nIF -e <name>...`, and the two
    /// `grep -E` patterns answered for this repo (no `. "$VAR"` line beside an assignment; one file
    /// with a joined source line).
    pub fn git(args: &[&[u8]]) -> Option<Vec<u8>> {
        let mut paths: Vec<&str> = FILES.iter().map(|(p, _)| *p).collect();
        paths.sort_unstable();
        let mut out = String::new();
        match args {
            [b"ls-files", ..] => paths.iter().for_each(|p| out += &format!("{p}\n")),
            [b"grep", b"-nIF", es @ ..] => {
                let pats: Vec<&str> = es
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .map(|e| std::str::from_utf8(e).unwrap())
                    .collect();
                for p in paths {
                    let text = FILES.iter().find(|(q, _)| *q == p).unwrap().1;
                    for (n, l) in text.lines().enumerate() {
                        if pats.iter().any(|e| l.contains(e)) {
                            out += &format!("{p}:{}:{l}\n", n + 1);
                        }
                    }
                }
            }
            [b"grep", b"-lIE", ..] => out += "a/main.sh\n",
            _ => {}
        }
        (!out.is_empty()).then(|| out.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> Repo<'static> {
        Repo::new(&fixture::git, &fixture::read)
    }

    #[test]
    fn find_reads_as_str_find() {
        assert_eq!(find(b"a run=1", b" run="), Some(1));
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"ab", b""), Some(0));
    }

    /// `<sourcer>\t<file>` pairs, one a line.
    fn pair_lines(pairs: &BTreeSet<(Vec<u8>, Vec<u8>)>) -> Vec<u8> {
        let mut out = vec![];
        for (a, b) in pairs {
            out.extend_from_slice(a);
            out.push(b'\t');
            out.extend_from_slice(b);
            out.push(b'\n');
        }
        out
    }

    fn lines(s: &BTreeSet<Vec<u8>>) -> String {
        String::from_utf8(set_lines(s)).unwrap()
    }

    #[test]
    fn srclines_joins_continuations_and_expands_groups() {
        let t = fixture::read(b"a/main.sh").unwrap();
        let only = String::from_utf8(srclines(&t, true)).unwrap();
        assert_eq!(
            only,
            "source \"$DIR\"/lib/x.sh \"$DIR\"/lib/y.sh\nlazy_lib    \"$DIR\"/lib/w.sh\n"
        );
        let all = srclines(&t, false);
        assert_eq!(records(&all).len(), 12);
        assert_eq!(srclines(b"a \\\n", false), b"a  \n");
    }

    #[test]
    fn source_lines_and_assignments_are_read_as_the_greps_were() {
        assert!(sources(b". x.sh"));
        assert!(sources(b"x && source y.sh"));
        assert!(sources(b"lazy_lib a.sh"));
        assert!(!sources(b"x.source y.sh"));
        assert!(!sources(b"./x.sh"));
        assert!(sources_var(b". \"$VAR\""));
        assert!(sources_var(b"source ${D}/x.sh"));
        assert!(!sources_var(b". ./x.sh"));
        assert!(assigns(b"  VAR=\"${VAR:-lib/x.sh}\""));
        assert!(assigns(b"local -r V=1"));
        assert!(!assigns(b"local -r =1"));
        assert!(!assigns(b"echo V=1"));
    }

    #[test]
    fn tail_drops_a_leading_variable_root_and_parent_steps() {
        let u = b" \"$SPLIT_DIR/lib/settle.sh\" ";
        assert_eq!(tail(u, 17, 9), b"lib/settle.sh");
        let u = b" ../../a/lib/x.sh ";
        assert_eq!(tail(u, 13, 4), b"a/lib/x.sh");
        let u = b" ./x.sh ";
        assert_eq!(tail(u, 3, 4), b"x.sh");
        let u = b" $x.sh ";
        assert_eq!(tail(u, 2, 4), b"x.sh");
    }

    #[test]
    fn resolve_keeps_the_sourcers_own_tree_first() {
        let pairs: Vec<(Vec<u8>, Vec<u8>)> = [
            ("a/main.sh", "lib/settle.sh"),
            ("b/run.sh", "a/lib/settle.sh"),
            ("zz/q.sh", "settle.sh"),
        ]
        .iter()
        .map(|(a, b)| (a.as_bytes().to_vec(), b.as_bytes().to_vec()))
        .collect();
        assert_eq!(
            String::from_utf8(pair_lines(&repo().resolve(&pairs))).unwrap(),
            "a/main.sh\ta/lib/settle.sh\nb/run.sh\ta/lib/settle.sh\nzz/q.sh\ta/lib/settle.sh\nzz/q.sh\tb/lib/settle.sh\n"
        );
    }

    #[test]
    fn edges_and_sourced_follow_source_lines_only() {
        let r = repo();
        assert_eq!(
            String::from_utf8(pair_lines(&r.edges(b"a/main.sh\nb/run.sh\na/lib/y.sh"))).unwrap(),
            "a/main.sh\ta/lib/settle.sh\na/main.sh\ta/lib/w.sh\na/main.sh\ta/lib/x.sh\na/main.sh\ta/lib/y.sh\nb/run.sh\ta/lib/settle.sh\n"
        );
        assert_eq!(
            lines(&r.sourced(b"a/main.sh")),
            "a/lib/settle.sh\na/lib/w.sh\na/lib/x.sh\na/lib/y.sh\n"
        );
    }

    #[test]
    fn sourcers_fanout_and_depth_read_the_joined_lines_too() {
        let r = repo();
        let j = r.joined();
        assert_eq!(
            String::from_utf8(j.clone()).unwrap(),
            "a/main.sh:0:source \"$DIR\"/lib/x.sh \"$DIR\"/lib/y.sh\na/main.sh:0:lazy_lib    \"$DIR\"/lib/w.sh\n"
        );
        assert_eq!(
            lines(&r.sourcers(b"a/lib/settle.sh", &j)),
            "a/main.sh\nb/run.sh\n"
        );
        assert_eq!(lines(&r.sourcers(b"a/lib/w.sh", &j)), "a/main.sh\n");
        assert_eq!(lines(&r.sourcers(b"a/lib/w.sh", b"")), "");
        assert_eq!(lines(&r.sourcers(b"", &j)), "");
        assert_eq!(lines(&r.fanout(b"a/lib/x.sh", &j)), "a/main.sh\n");
        assert_eq!(r.depth(b"a/lib/settle.sh", Some(0), &j), 1);
        assert_eq!(r.depth(b"a/lib/settle.sh", Some(5), &j), 99);
        assert_eq!(r.depth(b"a/lib/settle.sh", None, &j), 99);
    }
}
