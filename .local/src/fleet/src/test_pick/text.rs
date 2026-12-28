//! The text reads the judge ([`super::Judge`]) makes of a test line by line: bash's word, quote and
//! here-string readings, and the scope and shape reads of a test's helpers.

use super::{READERS, WRAPPERS};
use agent_core::pick::{records, uncomment};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// The lines of `x` as a here-string hands them on (`<<<"$x"`).
pub(super) fn lines(x: &[u8]) -> impl Iterator<Item = &[u8]> {
    x.split(|c| *c == b'\n')
}

/// `$(...)`'s reading of output: trailing newlines cut.
pub(super) fn trim_nl(mut v: Vec<u8>) -> Vec<u8> {
    while v.last() == Some(&b'\n') {
        v.pop();
    }
    v
}

/// `$(cat)`: NUL bytes dropped and trailing newlines cut.
pub(super) fn cat(text: &[u8]) -> Vec<u8> {
    trim_nl(text.iter().copied().filter(|c| *c != 0).collect())
}

/// `uncomment <<<"$x"` read by `$(...)`.
pub(super) fn uncommented(x: &[u8]) -> Vec<u8> {
    trim_nl(uncomment(&[x, b"\n"].concat()))
}

pub(super) fn join(ls: &[Vec<u8>]) -> Vec<u8> {
    ls.join(&b'\n')
}

pub(super) fn find(s: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() || n.len() > s.len() {
        return None;
    }
    s.windows(n.len()).position(|w| w == n)
}

/// `[[:space:]]`.
pub(super) fn space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `[A-Za-z0-9_./-]`: a byte a path or a longer name goes on with.
pub(super) fn path_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'/' | b'-')
}

/// `[A-Za-z0-9._-]`.
pub(super) fn file_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')
}

/// `[A-Za-z0-9_-]`.
pub(super) fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

pub(super) fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

pub(super) fn ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`.
pub(super) fn ident(w: &[u8]) -> bool {
    w.first().is_some_and(|c| ident_start(*c)) && w.iter().all(|c| ident_byte(*c))
}

pub(super) fn skip_space(s: &[u8], mut i: usize) -> usize {
    while s.get(i).is_some_and(|c| space(*c)) {
        i += 1;
    }
    i
}

/// awk's `split(s, a, /[[:space:]]+/)`: a leading run gives an empty first field, a trailing one an
/// empty last, and an empty `s` no field.
pub(super) fn split_space(s: &[u8]) -> Vec<&[u8]> {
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
pub(super) fn trim_read(s: &[u8]) -> &[u8] {
    let blank = |c: &u8| matches!(c, b' ' | b'\t');
    let a = s.iter().position(|c| !blank(c)).unwrap_or(s.len());
    let b = s.iter().rposition(|c| !blank(c)).map_or(a, |b| b + 1);
    &s[a..b.max(a)]
}

/// `s/^@test[[:space:]]+("[^"]*"|'[^']*')/<with>/`: a test's title replaced.
pub(super) fn untitle(s: &[u8], with: &[u8]) -> Option<Vec<u8>> {
    let r = s.strip_prefix(b"@test")?;
    let i = skip_space(r, 0);
    let q = *r.get(i).filter(|q| i > 0 && matches!(q, b'"' | b'\''))?;
    let close = r[i + 1..].iter().position(|c| *c == q)?;
    Some([with, &r[i + close + 2..]].concat())
}

/// The uses of `name` in `s` dropped, but for one that goes on a longer path or name
/// (`$REPO_ROOT/.local/bin/<name>`): a stub's or fake's naming of itself.
pub(super) fn unname(s: &[u8], name: &[u8]) -> Vec<u8> {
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
pub(super) fn stub_head(l: &[u8]) -> Option<(usize, &[u8])> {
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
pub(super) fn unstub(l: &[u8]) -> Vec<u8> {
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
pub(super) fn assertion(l: &[u8]) -> bool {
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

/// `sed -E 's/^[[:space:]]*load[[:space:]]+['"]?([^'" ]+).*/\1/p'`: what a `load` line loads.
pub(super) fn load_arg(l: &[u8]) -> Option<&[u8]> {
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
pub(super) fn alias_var(m: &[u8]) -> &[u8] {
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

/// `code` with each `$(dirname ...)` of the script's own path (`$0` or `${BASH_SOURCE[0]}`) written
/// as the repo directory the script sits in: `real`, the one its link resolves to, through
/// `readlink -f` or `realpath`, else `dir`, the one it was run from; each `dirname` nested in it
/// takes off one more directory, and one that climbs past the repo top stays as written. So a
/// sibling it runs as `"$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/<name>"` reads as the repo
/// path `<dir>/<name>`. Why: the bash dotfiles-drift ran dotfiles-autopull that way, so #6419's change to
/// autopull picked no dotfiles_drift.bats and main went red (ar-10641).
pub(super) fn own_dir(code: &[u8], dir: &[u8], real: &[u8]) -> Vec<u8> {
    const OPEN: &[u8] = b"$(dirname";
    let mut out = Vec::with_capacity(code.len());
    let mut i = 0;
    while let Some(k) = find(&code[i..], OPEN) {
        let p = i + k;
        // The `)` that closes this `$(` on its line, counting the ones nested in it; with none (a
        // `\` continuation, a quoted paren) it stays as written and the scan goes on past it.
        let mut depth = 0usize;
        let mut end = None;
        for (j, c) in code[p + 1..].iter().enumerate() {
            match c {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(p + 1 + j);
                        break;
                    }
                }
                b'\n' => break,
                _ => {}
            }
        }
        let Some(e) = end else {
            out.extend_from_slice(&code[i..p + OPEN.len()]);
            i = p + OPEN.len();
            continue;
        };
        let inner = &code[p + OPEN.len()..e];
        let own = find(inner, b"BASH_SOURCE").is_some() || find(inner, b"$0").is_some();
        let resolved = find(inner, b"readlink").is_some() || find(inner, b"realpath").is_some();
        let up = inner.windows(7).filter(|w| *w == b"dirname").count();
        let at = own
            .then(|| climb(if resolved { real } else { dir }, up))
            .flatten();
        out.extend_from_slice(&code[i..p]);
        out.extend_from_slice(at.unwrap_or(&code[p..=e]));
        i = e + 1;
    }
    out.extend_from_slice(&code[i..]);
    out
}

/// `dir` less its last `n` directories, the repo top as empty; None past the top.
fn climb(dir: &[u8], n: usize) -> Option<&[u8]> {
    let mut d = dir;
    for _ in 0..n {
        if d.is_empty() {
            return None;
        }
        d = d
            .iter()
            .rposition(|c| *c == b'/')
            .map_or(&d[..0], |k| &d[..k]);
    }
    Some(d)
}

/// The repo paths `$REPO_ROOT/<path>` names in `code` (`grep -oE '\$\{?REPO_ROOT\}?/[A-Za-z0-9._/-]+'`),
/// each once.
pub(super) fn repo_refs(code: &[u8]) -> BTreeSet<Vec<u8>> {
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
pub(super) fn to_last(l: &[u8]) -> Vec<u8> {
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
pub(super) fn runs(pre: &[u8]) -> bool {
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
    let last = lead_strip(t[t.len() - 1]);
    let num_opt = last.len() > 1 && last[0] == b'-' && last[1..].iter().all(u8::is_ascii_digit);
    if WRAPPERS.contains(&last.as_slice())
        || num_opt
        || last == b"--separate-stderr"
        || last == b"--keep-empty-lines"
        || wrapped(&t)
    {
        return true;
    }
    if adj {
        return last == b"-c" || stub_named(q);
    }
    assigns(&last)
}

/// The word with its leading quotes and parens dropped.
fn lead_strip(w: &[u8]) -> Vec<u8> {
    let i = w
        .iter()
        .position(|c| !matches!(c, b'"' | b'\'' | b'('))
        .unwrap_or(w.len());
    w[i..].to_vec()
}

/// The words end in a wrapper word and its own arguments (`timeout 10`, `nice -n 5`).
fn wrapped(t: &[&[u8]]) -> bool {
    for j in (0..t.len()).rev() {
        let w1 = lead_strip(t[j]);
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
        if !(w1.first() == Some(&b'-') || numeric || flag_arg) {
            return false;
        }
    }
    false
}

/// The word is a `VAR=` assignment whose value is not an open quote: the name after it is the
/// value's command (`X=fleet-dispatch`), not a word of a quoted string.
fn assigns(last: &[u8]) -> bool {
    let Some(eq) = last.iter().position(|c| *c == b'=') else {
        return false;
    };
    if !ident(&last[..eq]) {
        return false;
    }
    let k = &last[eq + 1..];
    let open = |qc: u8| k.first() == Some(&qc) && !(k.len() >= 3 && k.ends_with(&[qc]));
    !open(b'"') && !open(b'\'')
}

/// `^[[:space:]]*stub[[:space:]]+[^[:space:]]+$`.
pub(super) fn stub_named(q: &[u8]) -> bool {
    let i = skip_space(q, 0);
    let Some(r) = q[i..].strip_prefix(b"stub") else {
        return false;
    };
    let j = skip_space(r, 0);
    j > 0 && j < r.len() && r[j..].iter().all(|c| !space(*c))
}

/// Whether a name after `pre` is an argument of a command that only reads it: sed, grep, cat, a test.
pub(super) fn reads(pre: &[u8]) -> bool {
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
pub(super) fn tokens(s: &[u8], used: &mut HashSet<Vec<u8>>) {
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
pub(super) fn header(l: &[u8]) -> Option<&[u8]> {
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
pub(super) fn one_liner(l: &[u8]) -> bool {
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
pub(super) fn scope(orig: &[u8], files: &[Rc<Vec<u8>>]) -> Vec<u8> {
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
    let mut fns = Fns::default();
    for (fi, text) in files.iter().enumerate() {
        fns.read(fi, text, &mut out, &mut used);
    }
    let Fns {
        names,
        body,
        bfile,
        force,
    } = fns;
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

/// The functions of a test's helper files as [`scope`] reads them.
#[derive(Default)]
struct Fns {
    /// Each function's name, in the order it was defined.
    names: Vec<Vec<u8>>,
    body: HashMap<Vec<u8>, Vec<u8>>,
    /// The file each function was last defined in.
    bfile: HashMap<Vec<u8>, usize>,
    /// The files with a function that cannot be read to its end: kept whole.
    force: HashSet<usize>,
}

impl Fns {
    /// Read file `fi`'s functions into the bodies, and each line outside one into `out`.
    fn read(
        &mut self,
        fi: usize,
        text: &[u8],
        out: &mut Vec<Vec<u8>>,
        used: &mut HashSet<Vec<u8>>,
    ) {
        let mut open: Option<Vec<u8>> = None;
        let mut cur: Vec<&[u8]> = vec![];
        for l in records(text) {
            cur.push(l);
            let Some(f) = &open else {
                if let Some(name) = header(l) {
                    let name = name.to_vec();
                    let b = self.body.entry(name.clone()).or_insert_with(|| {
                        self.names.push(name.clone());
                        vec![]
                    });
                    b.push(b'\n');
                    b.extend_from_slice(l);
                    self.bfile.insert(name.clone(), fi);
                    if one_liner(l) {
                        cur.clear();
                    } else {
                        open = Some(name);
                    }
                    continue;
                }
                out.push(l.to_vec());
                tokens(l, used);
                cur.clear();
                continue;
            };
            let b = self.body.get_mut(f).expect("an open function has a body");
            b.push(b'\n');
            b.extend_from_slice(l);
            if l.first() == Some(&b'}') {
                open = None;
                cur.clear();
            }
        }
        if open.is_some() {
            self.force.insert(fi);
            for c in cur {
                out.push(c.to_vec());
                tokens(c, used);
            }
        }
    }
}
