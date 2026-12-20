//! The touched names closed over calls through the function bodies of a set of shell files
//! (`.local/lib/test-pick.sh` `_test_pick_close`). Each line is read by [`Spans`] for the function
//! it sits in and by [`code`] for its words that can call, and a touched name reaches each body
//! with such a word, whose own names are then touched, as far as `depth` files out.
//!
//! A name is visible only to the files that share a process with its file ([`Repo::edges`]), so two
//! tools' `main` are two functions. A body that calls a touched name marks its file reached (`R`);
//! a top-level one marks the file (`F`), and in a file [`Spans`] cannot read either marks the file
//! and touches every name it defines.
//!
//! Verb dispatchers: a `case "${1:-}" in` in a function named main, or in the top-level code of a
//! file, gives each arm body a key of its own (its labels, a label that is no plain word as `*`),
//! so a touched name in an arm reaches those verbs (`V` lines) and not the whole function or file.
//! Every plain label of a dispatcher is an `A` line. A body is cut at its `;;` outside quotes and
//! inner cases; one this cannot read to the end marks the file unreadable (bad), which is the
//! whole-file reach. A data line led by `#` is a comment of the program it holds (jq, awk, a
//! heredoc), so its words call nothing unless it runs a `$(` or backtick (ar-9354: jq comments in
//! the fleet-dispatch entry naming gate and picks marked its top level and picked every
//! fleet-dispatch test). Why: ar-8039 (a one-function change to origin-repo.sh picked 235 of 363
//! unit files).

use super::code::{code, execs, nocomment, prefixes, runs, scan};
use super::graph::{read_lines, Repo};
use super::span::{skip_blank, Spans};
use super::{blank, records};
use std::collections::{BTreeSet, HashMap, HashSet};

/// A body that can call: a file's top-level code, a function (its 1-based id) or a dispatcher arm.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Top(usize),
    Fn(usize),
    Arm(usize),
}

/// A dispatcher arm: its file and its labels.
struct Arm {
    file: usize,
    labels: Vec<Vec<u8>>,
}

/// The per-file reading state: whether the last code line runs its quotes (`tl` false) or hands
/// them to a shell (`ex`), the dispatcher state (`ds`: 0 outside, 1 between arms, 2 in arm `dk`;
/// `dd` the inner cases open), the open cases (`cz`), and the heredoc and quote stack before the
/// line (`ph`, `pq`).
#[derive(Default)]
struct St {
    tl: bool,
    ex: bool,
    ds: u8,
    dd: usize,
    cz: usize,
    dk: usize,
    bad: bool,
    ph: bool,
    pq: Vec<u8>,
}

/// Which bodies hold each word that can call (`idx`) and each that builds a name (`pidx`).
#[derive(Default)]
struct Index {
    seen: HashSet<(Vec<u8>, bool, Key)>,
    idx: HashMap<Vec<u8>, Vec<Key>>,
    pidx: HashMap<Vec<u8>, Vec<Key>>,
}

impl Index {
    fn line(&mut self, k: Key, s: &[u8], data: bool) {
        let owned;
        let s = if data {
            s
        } else {
            owned = code(nocomment(s));
            &owned
        };
        let (mut c, mut b) = (HashSet::new(), HashSet::new());
        scan(s, &mut c, &mut b);
        for t in c {
            if self.seen.insert((t.clone(), false, k)) {
                self.idx.entry(t).or_default().push(k);
            }
        }
        for t in b {
            if self.seen.insert((t.clone(), true, k)) {
                self.pidx.entry(t).or_default().push(k);
            }
        }
    }
}

fn sep_before(s: &[u8], p: usize, set: &[u8]) -> bool {
    p == 0 || blank(s[p - 1]) || set.contains(&s[p - 1])
}

/// `s[i..]` starts with `kw` and no `[A-Za-z0-9_]` follows it.
fn word_kw(s: &[u8], i: usize, kw: &[u8]) -> bool {
    s[i..].starts_with(kw)
        && s.get(i + kw.len())
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
}

/// `(^|[[:space:];&|(])case[[:space:]].*[[:space:]]in([[:space:]]|$)`.
fn opens_case(s: &[u8]) -> bool {
    (0..s.len()).any(|p| {
        s[p..].starts_with(b"case")
            && sep_before(s, p, b";&|(")
            && s.get(p + 4).is_some_and(|c| blank(*c))
            && (p + 5..s.len()).any(|q| {
                blank(s[q])
                    && s[q + 1..].starts_with(b"in")
                    && s.get(q + 3).is_none_or(|c| blank(*c))
            })
    })
}

/// `(^|[[:space:];&|])esac([[:space:];)]|$)`.
fn closes_case(s: &[u8]) -> bool {
    (0..s.len()).any(|p| {
        s[p..].starts_with(b"esac")
            && sep_before(s, p, b";&|")
            && s.get(p + 4)
                .is_none_or(|c| blank(*c) || *c == b';' || *c == b')')
    })
}

/// `(^|[[:space:];&|({])set[[:space:]]+--`: a line that resets the arguments a dispatcher reads.
fn sets_args(s: &[u8]) -> bool {
    (0..s.len()).any(|p| {
        s[p..].starts_with(b"set") && sep_before(s, p, b";&|({") && {
            let k = skip_blank(s, p + 3);
            k > p + 3 && s[k..].starts_with(b"--")
        }
    })
}

fn label_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'*' | b'-')
}

fn piece_byte(c: u8) -> bool {
    !(blank(c) || matches!(c, b'(' | b')' | b'|'))
}

/// The length of a case label list at the start of `s`, its `)` included:
/// `^ws*<p>+(ws*\|ws*<p>+)*\)` for the labels of an open case, and for an arm
/// (`arm`) `^ws*\(?<p>+(ws*\|ws*<p>+)*ws*\)` with `<p>` any byte but a blank, a paren or `|`.
fn labels_len(s: &[u8], arm: bool) -> Option<usize> {
    let piece: fn(u8) -> bool = if arm { piece_byte } else { label_byte };
    let run = |i: usize| i + s[i..].iter().take_while(|c| piece(**c)).count();
    let mut i = skip_blank(s, 0);
    if arm && s.get(i) == Some(&b'(') {
        i += 1;
    }
    let e = run(i);
    if e == i {
        return None;
    }
    i = e;
    loop {
        let j = skip_blank(s, i);
        if s.get(j) != Some(&b'|') {
            break;
        }
        let k = skip_blank(s, j + 1);
        let e = run(k);
        if e == k {
            break;
        }
        i = e;
    }
    if arm {
        i = skip_blank(s, i);
    }
    (s.get(i) == Some(&b')')).then_some(i + 1)
}

/// The end of `\}?"?[[:space:]]+in([[:space:]]|$)` from `j`.
fn in_end(s: &[u8], mut j: usize) -> Option<usize> {
    if s.get(j) == Some(&b'}') {
        j += 1;
    }
    if s.get(j) == Some(&b'"') {
        j += 1;
    }
    let k = skip_blank(s, j);
    if k == j || !s[k..].starts_with(b"in") {
        return None;
    }
    let e = k + 2;
    match s.get(e) {
        None => Some(e),
        Some(c) if blank(*c) => Some(e + 1),
        _ => None,
    }
}

/// The end of the longest `case[[:space:]]+"?\$\{?1(:?[-=][^}" ]*)?\}?"?[[:space:]]+in([[:space:]]|$)`
/// at `i`.
fn dispatch_at(s: &[u8], i: usize) -> Option<usize> {
    if !s[i..].starts_with(b"case") {
        return None;
    }
    let mut j = skip_blank(s, i + 4);
    if j == i + 4 {
        return None;
    }
    if s.get(j) == Some(&b'"') {
        j += 1;
    }
    if s.get(j) != Some(&b'$') {
        return None;
    }
    j += 1;
    if s.get(j) == Some(&b'{') {
        j += 1;
    }
    if s.get(j) != Some(&b'1') {
        return None;
    }
    j += 1;
    let mut best = in_end(s, j);
    let mut g = j;
    if s.get(g) == Some(&b':') {
        g += 1;
    }
    if matches!(s.get(g), Some(b'-' | b'=')) {
        g += 1;
        let max = g + s[g..]
            .iter()
            .take_while(|c| !matches!(c, b'}' | b'"' | b' '))
            .count();
        for e in g..=max {
            best = best.max(in_end(s, e));
        }
    }
    best
}

/// The leftmost-longest match of the dispatcher opener
/// `(^|[[:space:];&|{(])case[[:space:]]+"?\$\{?1(...)?\}?"?[[:space:]]+in([[:space:]]|$)`: its start
/// (the separator before `case` included) and end.
fn dispatch(s: &[u8]) -> Option<(usize, usize)> {
    for p in 0..s.len() {
        let mut best = if p == 0 { dispatch_at(s, 0) } else { None };
        if blank(s[p]) || b";&|{(".contains(&s[p]) {
            best = best.max(dispatch_at(s, p + 1));
        }
        if let Some(e) = best {
            return Some((p, e));
        }
    }
    None
}

/// Where an arm body ends on this line: at its `;;` (true) or at the `esac` that closes the
/// dispatcher (false), outside quotes and inner cases; None when it goes on past the line.
fn arm_stop(rest: &[u8], dd: &mut usize) -> Option<(usize, bool)> {
    let (mut q, mut i) = (0u8, 0);
    while i < rest.len() {
        let c = rest[i];
        if q != 0 {
            i += if c == b'\\' && q == b'"' { 2 } else { 1 };
            if c == q {
                q = 0;
            }
            continue;
        }
        if c == b'\\' {
            i += 2;
            continue;
        }
        if c == b'"' || c == b'\'' {
            q = c;
            i += 1;
            continue;
        }
        if c == b'#' && sep_before(rest, i, b";&|(") {
            return None;
        }
        if c == b';' && rest.get(i + 1) == Some(&b';') {
            if *dd == 0 {
                return Some((i, true));
            }
            i += 2;
            continue;
        }
        if sep_before(rest, i, b";&|({") {
            if word_kw(rest, i, b"case") {
                *dd += 1;
                i += 3;
            } else if word_kw(rest, i, b"esac") {
                if *dd == 0 {
                    return Some((i, false));
                }
                *dd -= 1;
                i += 3;
            }
        }
        i += 1;
    }
    None
}

/// The files read: their spans, reading state, the arms found and the index of their words.
struct Reader {
    sp: Spans,
    st: Vec<St>,
    arms: Vec<Arm>,
    ix: Index,
}

impl Reader {
    /// Reads one data line (a heredoc body, or the body of a quote a line opened as data).
    fn feed_data(&mut self, f: usize, key: Key, s: &[u8]) {
        let lead = skip_blank(s, 0);
        if s.get(lead) == Some(&b'#') && !(s.windows(2).any(|w| w == b"$(") || s.contains(&b'`')) {
            return;
        }
        let st = &mut self.st[f];
        let k = if st.ds == 2 { Key::Arm(st.dk) } else { key };
        let q = st.pq.last().copied();
        // A line inside a single quote is data up to its closing quote (a jq or awk program), unless
        // the line that opened the quote hands it to a shell; what follows is code again under a `$(`.
        if !st.ph && !st.ex && matches!(q, Some(b'\'' | b'a')) {
            let mut i = 0;
            while i < s.len() && s[i] != b'\'' {
                i += if s[i] == b'\\' && q == Some(b'a') {
                    2
                } else {
                    1
                };
            }
            if i >= s.len() {
                return;
            }
            let outer = st.pq.len().checked_sub(2).map(|j| st.pq[j]);
            let w = &s[i + 1..];
            st.tl = !runs(w);
            st.ex = execs(w);
            self.ix.line(k, w, outer.is_some_and(|c| c != b'('));
            return;
        }
        if st.ph || !st.tl || runs(s) {
            self.ix.line(k, s, true);
            return;
        }
        // The body of a quote a line opened as data: only the code after its closing quote is read.
        if !self.sp.files[f].quotes().is_empty() {
            return;
        }
        let q = match st.pq.as_slice() {
            [c @ (b'"' | b'\'')] => *c,
            _ => {
                self.ix.line(k, s, true);
                return;
            }
        };
        let mut i = 0;
        while i < s.len() && s[i] != q {
            i += if s[i] == b'\\' && q == b'"' { 2 } else { 1 };
        }
        let w = s.get(i + 1..).unwrap_or_default();
        st.tl = !runs(w);
        st.ex = execs(w);
        self.ix.line(k, w, false);
    }

    /// Reads one code line.
    fn feed_code(&mut self, f: usize, key: Key, mut s: &[u8]) {
        let st = &mut self.st[f];
        st.tl = !runs(s);
        st.ex = execs(s);
        if opens_case(s) {
            st.cz += 1;
        }
        if st.cz > 0 && closes_case(s) {
            st.cz -= 1;
        }
        // A case label (`gate)`) names a value, not a call, inside an open case only: a `)` that
        // closes a `$(` or a subshell is not one.
        if st.cz > 0 && st.ds != 1 && st.pq.last() != Some(&b'(') {
            if let Some(n) = labels_len(s, false).filter(|n| s.get(*n) != Some(&b')')) {
                s = &s[n..];
            }
        }
        if st.ds != 0 {
            return self.dispatcher(f, key, s);
        }
        let main = match key {
            Key::Fn(id) => self.sp.names(id).iter().any(|n| n == "main"),
            _ => true,
        };
        match dispatch(s).filter(|_| main) {
            None => self.ix.line(key, s, false),
            Some((p, e)) => {
                self.ix.line(key, &s[..p], false);
                let st = &mut self.st[f];
                st.ds = 1;
                st.dd = 0;
                self.dispatcher(f, key, &s[e..]);
            }
        }
    }

    /// Reads the rest of a line inside a dispatcher: arm labels, arm bodies and its `esac`.
    fn dispatcher(&mut self, f: usize, key: Key, mut rest: &[u8]) {
        while !rest.iter().all(|c| blank(*c)) {
            let st = &mut self.st[f];
            if st.ds == 1 {
                let i = skip_blank(rest, 0);
                if rest.get(i) == Some(&b'#') {
                    return;
                }
                if word_kw(rest, i, b"esac") {
                    st.ds = 0;
                    return self.feed_code(f, key, &rest[i + 4..]);
                }
                let Some(n) = labels_len(rest, true) else {
                    st.bad = true;
                    st.ds = 0;
                    return self.ix.line(key, rest, false);
                };
                let labels = rest[..n - 1]
                    .iter()
                    .filter(|c| !(blank(**c) || matches!(c, b'(' | b')')))
                    .copied()
                    .collect::<Vec<u8>>()
                    .split(|c| *c == b'|')
                    .map(|a| {
                        let plain = a.first().is_some_and(u8::is_ascii_alphabetic)
                            && a.iter()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
                        if plain {
                            a.to_vec()
                        } else {
                            b"*".to_vec()
                        }
                    })
                    .collect();
                self.arms.push(Arm { file: f, labels });
                st.dk = self.arms.len() - 1;
                st.ds = 2;
                st.dd = 0;
                rest = &rest[n..];
                continue;
            }
            if sets_args(rest) {
                st.bad = true;
            }
            let dk = Key::Arm(st.dk);
            let Some((i, dsemi)) = arm_stop(rest, &mut st.dd) else {
                return self.ix.line(dk, rest, false);
            };
            self.ix.line(dk, &rest[..i], false);
            rest = if dsemi { &rest[i + 2..] } else { &rest[i..] };
            self.st[f].ds = 1;
        }
    }

    /// Reads the lines of file `f`.
    fn read(&mut self, f: usize, text: &[u8]) {
        for s in records(text) {
            let fs = &self.sp.files[f];
            self.st[f].ph = fs.in_heredoc();
            self.st[f].pq = fs.quotes().to_vec();
            self.sp.span(f, s);
            let line = *self.sp.files[f].lines.last().expect("span pushes a line");
            let lead = skip_blank(s, 0);
            if s.get(lead) == Some(&b'#') && !line.h {
                continue;
            }
            let key = if line.sid != 0 {
                Key::Fn(line.sid)
            } else {
                Key::Top(f)
            };
            if line.h {
                self.feed_data(f, key, s);
            } else {
                self.feed_code(f, key, s);
            }
        }
    }
}

/// The walk from the touched names: the names queued once per file that defines them (None for
/// the touched names of the changed libs, which every file sees), and what they reached.
#[derive(Default)]
struct Walk {
    maxd: f64,
    maxq: u32,
    chg: HashSet<usize>,
    bad: Vec<bool>,
    rev: HashMap<usize, Vec<usize>>,
    fwd: HashMap<usize, Vec<usize>>,
    vis: HashMap<usize, HashSet<usize>>,
    t: HashSet<(Vec<u8>, Option<usize>)>,
    q: Vec<(Vec<u8>, Option<usize>, u32)>,
    done: HashSet<Key>,
    donef: HashSet<usize>,
    reach: HashSet<usize>,
    top: HashSet<usize>,
    vhit: HashSet<usize>,
}

impl Walk {
    fn add(&mut self, n: &[u8], sc: Option<usize>, d: u32) {
        if self.t.insert((n.to_vec(), sc)) {
            self.q.push((n.to_vec(), sc, d));
            self.maxq = self.maxq.max(d);
        }
    }

    /// Queues the names function `id` defines, last first.
    fn names(&mut self, r: &Reader, id: usize, d: u32) {
        let f = r.sp.ffile[id - 1];
        for n in r.sp.names(id).iter().rev() {
            self.add(n.as_bytes(), Some(f), d);
        }
    }

    /// Whether file `g` shares a process with `f`: it is in what some file that is `f` or sources
    /// `f`, to any depth, sources, to any depth. Read once per `f`.
    fn sees(&mut self, f: usize, g: usize) -> bool {
        if !self.vis.contains_key(&f) {
            let mut up = HashSet::from([f]);
            let mut st = vec![f];
            while let Some(x) = st.pop() {
                for &y in self.rev.get(&x).into_iter().flatten() {
                    if up.insert(y) {
                        st.push(y);
                    }
                }
            }
            let mut vis = HashSet::new();
            for &r in &up {
                if !vis.insert(r) {
                    continue;
                }
                st.push(r);
                while let Some(x) = st.pop() {
                    for &y in self.fwd.get(&x).into_iter().flatten() {
                        if vis.insert(y) {
                            st.push(y);
                        }
                    }
                }
            }
            self.vis.insert(f, vis);
        }
        self.vis[&f].contains(&g)
    }

    /// A body that calls a touched name: its file is reached and its names are touched.
    fn hit(&mut self, r: &Reader, files: &[Vec<u8>], k: Key, sc: Option<usize>, mut d: u32) {
        let f = match k {
            Key::Top(f) => f,
            Key::Fn(id) => r.sp.ffile[id - 1],
            Key::Arm(a) => r.arms[a].file,
        };
        if sc.is_some_and(|s| !self.sees(s, f)) {
            return;
        }
        if sc.map_or(!self.chg.contains(&f), |s| s != f) {
            d += 1;
        }
        if f64::from(d) > self.maxd || self.done.contains(&k) {
            return;
        }
        let bad = self.bad[f];
        self.done.insert(k);
        if let (Key::Arm(a), false) = (k, bad) {
            self.vhit.insert(a);
            if has_ext(&files[f]) {
                self.reach.insert(f);
            }
            return;
        }
        self.reach.insert(f);
        if matches!(k, Key::Top(_)) || bad {
            self.top.insert(f);
        }
        if !bad {
            if let Key::Fn(id) = k {
                self.names(r, id, d);
            }
            return;
        }
        if self.donef.insert(f) {
            for id in 1..=r.sp.ffile.len() {
                if r.sp.ffile[id - 1] == f {
                    self.names(r, id, d);
                }
            }
        }
    }
}

/// `\.[A-Za-z0-9]+$`.
fn has_ext(f: &[u8]) -> bool {
    let k = f
        .iter()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    k > 0 && k < f.len() && f[f.len() - k - 1] == b'.'
}

/// awk's reading of a string as a number: its longest numeric prefix after blanks, else 0.
fn awk_num(s: &[u8]) -> f64 {
    let s = &s[skip_blank(s, 0)..];
    (1..=s.len())
        .rev()
        .find_map(|k| {
            let p = std::str::from_utf8(&s[..k]).ok()?;
            let ok = p
                .bytes()
                .all(|c| c.is_ascii_digit() || b"+-.eE".contains(&c))
                && !p.ends_with(['e', 'E']);
            ok.then(|| p.parse::<f64>().ok()).flatten()
        })
        .unwrap_or(0.0)
}

/// Interns file names, the libs read first so a lib's id is its [`Spans`] file index.
#[derive(Default)]
struct Names {
    ids: HashMap<Vec<u8>, usize>,
    names: Vec<Vec<u8>>,
}

impl Names {
    fn id(&mut self, n: &[u8]) -> usize {
        if let Some(i) = self.ids.get(n) {
            return *i;
        }
        self.names.push(n.to_vec());
        self.ids.insert(n.to_vec(), self.names.len() - 1);
        self.names.len() - 1
    }
}

/// `_test_pick_close <touched> <files> <changed libs> <depth>`: prints `N <name>` for each touched
/// name a test can call, `R <file>` for each file with code that calls a touched name it can see,
/// `F <file>` for each whose top-level code does, and the `V <file>\t<verb>` and `A <file>\t<verb>`
/// lines of the dispatchers, each group sorted. `touched` and `changed` are one a line, `files`
/// the lib paths (one a line, a missing one skipped), `depth` how many files out a call is followed
/// (awk's number of it, 0 when it is none).
pub fn close(repo: &Repo, touched: &[u8], files: &[u8], changed: &[u8], depth: &[u8]) -> Vec<u8> {
    let mut nm = Names::default();
    let mut libs = vec![];
    for f in read_lines(files) {
        if f.is_empty() || nm.ids.contains_key(f) {
            continue;
        }
        if let Some(text) = repo.read(f) {
            nm.id(f);
            libs.push(text);
        }
    }
    let mut r = Reader {
        sp: Spans::default(),
        st: vec![],
        arms: vec![],
        ix: Index::default(),
    };
    for (i, text) in libs.iter().enumerate() {
        r.sp.add_file();
        r.st.push(St::default());
        r.read(i, text);
    }
    r.sp.finish();
    let mut w = Walk {
        maxd: awk_num(depth),
        ..Walk::default()
    };
    w.bad = (0..libs.len())
        .map(|i| r.sp.files[i].bad || r.st[i].bad || r.st[i].ds != 0)
        .collect();
    let mut srcd = HashSet::new();
    for (from, to) in repo.edges(files) {
        let (a, b) = (nm.id(&from), nm.id(&to));
        w.rev.entry(b).or_default().push(a);
        w.fwd.entry(a).or_default().push(b);
        srcd.insert(b);
    }
    w.chg = records(changed)
        .into_iter()
        .filter(|l| !l.is_empty())
        .map(|l| nm.id(l))
        .collect();
    w.bad.resize(nm.names.len(), false);
    for n in records(touched).into_iter().filter(|l| !l.is_empty()) {
        w.add(n, None, 0);
    }
    walk(&mut w, &r, &nm.names);
    report(&w, &r, &nm.names, &srcd)
}

/// Shortest depth first, so a body reached by two paths counts at the nearer one (a plain queue
/// reaches a name one file out before a later name in the same file).
fn walk(w: &mut Walk, r: &Reader, files: &[Vec<u8>]) {
    let mut lv = 0;
    while lv <= w.maxq {
        let mut qi = 0;
        while qi < w.q.len() {
            let (n, sc, d) = w.q[qi].clone();
            qi += 1;
            if d != lv {
                continue;
            }
            for k in r.ix.idx.get(&n).into_iter().flatten() {
                w.hit(r, files, *k, sc, d);
            }
            let mut p = HashSet::new();
            prefixes(&n, &mut p);
            for x in p.into_iter().collect::<BTreeSet<_>>() {
                for k in r.ix.pidx.get(&x).into_iter().flatten() {
                    w.hit(r, files, *k, sc, d);
                }
            }
        }
        lv += 1;
    }
}

fn report(w: &Walk, r: &Reader, files: &[Vec<u8>], srcd: &HashSet<usize>) -> Vec<u8> {
    let mut out = vec![];
    let mut group = |tag: &[u8], set: BTreeSet<Vec<u8>>| {
        for l in set {
            out.extend_from_slice(tag);
            out.extend_from_slice(&l);
            out.push(b'\n');
        }
    };
    let n =
        w.t.iter()
            .filter(|(_, sc)| sc.is_none_or(|s| srcd.contains(&s)))
            .map(|(n, _)| n.clone());
    group(b"N ", n.collect());
    group(b"R ", w.reach.iter().map(|f| files[*f].clone()).collect());
    group(b"F ", w.top.iter().map(|f| files[*f].clone()).collect());
    let verb = |a: &Arm, l: &[u8]| [&files[a.file][..], b"\t", l].concat();
    let v = w
        .vhit
        .iter()
        .flat_map(|a| r.arms[*a].labels.iter().map(|l| verb(&r.arms[*a], l)));
    group(b"V ", v.collect());
    let a = r.arms.iter().filter(|a| !w.bad[a.file]).flat_map(|a| {
        a.labels
            .iter()
            .filter(|l| l.as_slice() != b"*")
            .map(|l| verb(a, l))
    });
    group(b"A ", a.collect());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::graph::fixture;

    const SCOPE: &[u8] = b"a/main.sh\na/lib/settle.sh\na/lib/x.sh\na/lib/y.sh\na/lib/w.sh\nb/run.sh\nb/lib/settle.sh";

    fn run(touched: &str, changed: &str, depth: &str) -> String {
        let repo = Repo::new(&fixture::git, &fixture::read);
        let out = close(
            &repo,
            touched.as_bytes(),
            SCOPE,
            changed.as_bytes(),
            depth.as_bytes(),
        );
        let mut l: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
        l.sort_unstable();
        l.join("\n")
    }

    const ARMS: &str = "A a/main.sh\tgo\nA a/main.sh\thalt\nA a/main.sh\tstop\n";

    #[test]
    fn a_name_reaches_its_callers_in_the_files_that_share_its_process() {
        // b/run.sh sources a/lib/settle.sh, so its settle call reaches x_fn; b/lib/settle.sh's does not.
        assert_eq!(
            run("x_fn", "a/lib/x.sh", "99"),
            format!("{ARMS}N settle\nN x_fn\nR a/lib/settle.sh\nR a/lib/x.sh\nR a/main.sh\nR b/run.sh\nV a/main.sh\tgo")
        );
    }

    #[test]
    fn a_dispatcher_arm_reaches_only_its_own_verbs() {
        assert_eq!(
            run("y_fn", "a/lib/y.sh", "99"),
            format!(
                "{ARMS}N y_fn\nR a/lib/y.sh\nR a/main.sh\nV a/main.sh\thalt\nV a/main.sh\tstop"
            )
        );
    }

    #[test]
    fn depth_one_stops_at_the_direct_callers() {
        assert_eq!(
            run("x_fn", "a/lib/x.sh", "1"),
            format!("{ARMS}N settle\nN x_fn\nR a/lib/settle.sh\nR a/lib/x.sh")
        );
    }
}
