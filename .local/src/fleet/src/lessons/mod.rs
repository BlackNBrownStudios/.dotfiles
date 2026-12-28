//! lessons: hand a session the lessons that fit its work, and archive the ones nothing uses
//! (`usage.txt`). This file is the one parser of a lessons file; session_outcomes reads it too.
//!
//! A lesson is a `## ` section, or a `- ` bullet that starts with a date (`2026-`, `**2026-`,
//! `**[2026-`), ends its bold title in a dated parenthetical (`**Title (2026-09-27, dream).**`),
//! stands before any section, or sits under a day group (a `## ` heading that is only a date). Its
//! key hashes the first 160 chars of its first line. The text is bytes, never characters, so a key
//! is the same under any locale. Delivery log, sig hits and the nightly caller:
//! ~/.config/agentctl/DREAMING.md "Lesson delivery and archive".

mod cli;
mod rank;
mod rewrite;
#[cfg(test)]
mod tests;

pub use cli::cli;

use std::collections::HashMap;

/// The bytes a key hashes: the first line, whitespace runs as one space, trimmed.
const KEY_BYTES: usize = 160; // mechanism: the key the delivery log and markers carry
/// The bytes of a first line a listing shows.
pub(crate) const SHOWN: usize = 100; // mechanism: one listing column

/// One lesson: its first line (`title`, after the `## ` or `- `), the line it starts on, its last
/// line that is not blank, its bytes, its text (lowercased, one line), the regex of each sig marker,
/// the keys its supersedes markers name, its highest seen count and its last enforced_by marker.
#[derive(Default)]
pub struct Lesson {
    pub title: Vec<u8>,
    pub start: usize,
    pub end: usize,
    pub bytes: usize,
    pub key: String,
    pub date: Vec<u8>,
    text: Vec<u8>,
    sigs: Vec<Vec<u8>>,
    sups: Vec<String>,
    swept: u64,
    enf: Vec<u8>,
}

/// A parsed file: its lines, the lesson each line belongs to (`own`, 1-based, 0 for none), the
/// day-group heading lines (`head`) and the lessons in file order.
pub struct Doc {
    pub raw: Vec<Vec<u8>>,
    own: Vec<usize>,
    head: Vec<bool>,
    pub ls: Vec<Lesson>,
}

impl Doc {
    /// Lesson `r`, 1-based as `own` counts.
    fn l(&self, r: usize) -> &Lesson {
        &self.ls[r - 1]
    }

    /// The lesson line `l` (1-based) belongs to, 0 for none.
    fn own(&self, l: usize) -> usize {
        self.own.get(l - 1).copied().unwrap_or(0)
    }
}

/// awk's `[[:space:]]` in the C locale.
pub(crate) fn is_sp(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

pub(crate) fn nonblank(s: &[u8]) -> bool {
    s.iter().any(|&b| !is_sp(b))
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The records awk reads: split on newline, no empty record after a final one.
pub(crate) fn lines(src: &[u8]) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = src.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    if src.is_empty() || src.ends_with(b"\n") {
        v.pop();
    }
    v
}

fn digit(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_digit)
}

/// `20[0-9][0-9]-[01][0-9]-[0-3][0-9]` at `i`.
fn date_at(s: &[u8], i: usize) -> bool {
    s.len() >= i + 10
        && s[i..i + 2] == *b"20"
        && digit(s, i + 2)
        && digit(s, i + 3)
        && s[i + 4] == b'-'
        && matches!(s[i + 5], b'0' | b'1')
        && digit(s, i + 6)
        && s[i + 7] == b'-'
        && matches!(s[i + 8], b'0'..=b'3')
        && digit(s, i + 9)
}

/// The first date in `s`.
pub(crate) fn first_date(s: &[u8]) -> Option<&[u8]> {
    (0..s.len()).find(|&i| date_at(s, i)).map(|i| &s[i..i + 10])
}

/// A `## ` heading that is only a date: `## (**)?DATE(**)? *(\([^)]*\))? *`.
fn day_heading(s: &[u8]) -> bool {
    let mut p = 3;
    if s[p..].starts_with(b"**") {
        p += 2;
    }
    if !date_at(s, p) {
        return false;
    }
    p += 10;
    if s[p..].starts_with(b"**") {
        p += 2;
    }
    let skip = |mut p: usize| {
        while s.get(p).is_some_and(|&b| is_sp(b)) {
            p += 1;
        }
        p
    };
    p = skip(p);
    if s.get(p) == Some(&b'(') {
        match s[p..].iter().position(|&b| b == b')') {
            Some(c) => p = skip(p + c + 1),
            None => return false,
        }
    }
    p == s.len()
}

/// A bullet that opens a lesson under a titled heading: `- (**[?)?DATE`, or a bold title that ends
/// in a dated parenthetical and a period, `- **[^*]*(DATE[^)]*).**`.
fn dated_bullet(s: &[u8]) -> bool {
    if date_at(s, 2) {
        return true;
    }
    if !s[2..].starts_with(b"**") {
        return false;
    }
    if date_at(s, 4) || (s.get(4) == Some(&b'[') && date_at(s, 5)) {
        return true;
    }
    let mut q = 4;
    while q < s.len() && s[q] != b'*' {
        if s[q] == b'(' && date_at(s, q + 1) {
            let close = s[q + 11..]
                .iter()
                .position(|&b| b == b')')
                .map(|c| q + 11 + c);
            if close.is_some_and(|c| s[c + 1..].starts_with(b".**")) {
                return true;
            }
        }
        q += 1;
    }
    false
}

/// Whitespace runs as one space, one leading and one trailing space dropped.
pub(crate) fn squeeze(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        if is_sp(b) {
            if out.last() != Some(&b' ') {
                out.push(b' ');
            }
        } else {
            out.push(b);
        }
    }
    if out.first() == Some(&b' ') {
        out.remove(0);
    }
    if out.last() == Some(&b' ') {
        out.pop();
    }
    out
}

/// djb2 over bytes, as eight hex digits.
pub(crate) fn hash(s: &[u8]) -> String {
    let h = s
        .iter()
        .fold(5381u64, |h, &b| (h * 33 + u64::from(b)) % (1 << 32));
    format!("{h:08x}")
}

/// The key of a first line.
pub(crate) fn key_of(first: &[u8]) -> String {
    let k = squeeze(first);
    hash(&k[..k.len().min(KEY_BYTES)])
}

/// Each well-formed `prefix<VALUE> -->` marker of a line, left to right; `ok` says what a value may be.
fn markers<'a>(line: &'a [u8], prefix: &[u8], ok: impl Fn(&[u8]) -> bool) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = find(&line[at..], prefix).map(|i| at + i) {
        let body = i + prefix.len();
        match find(&line[body..], b" -->") {
            Some(len) if ok(&line[body..body + len]) => {
                out.push(&line[body..body + len]);
                at = body + len + 4;
            }
            _ => at = i + 1,
        }
    }
    out
}

/// The sig regex of a line: its last `<!-- sig:` marker, a `NNNN-NN-NN` date, the regex up to the
/// first ` -->`. The grammar session_outcomes keys lesson_hits on.
fn sig(line: &[u8]) -> Option<&[u8]> {
    const OPEN: &[u8] = b"<!-- sig:";
    let at = line.windows(OPEN.len()).rposition(|w| w == OPEN)?;
    let s = &line[at + OPEN.len()..];
    let shape = s.len() >= 12
        && [0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|&i| s[i].is_ascii_digit())
        && s[4] == b'-'
        && s[7] == b'-'
        && s[10] == b' ';
    let rest = &s[11.min(s.len())..];
    match find(rest, b" -->") {
        Some(len) if shape && len > 0 => Some(&rest[..len]),
        _ => None,
    }
}

/// The highest `<!-- seen:N ` count on a line.
fn seen_max(line: &[u8]) -> u64 {
    const OPEN: &[u8] = b"<!-- seen:";
    let mut best = 0;
    let mut at = 0;
    while let Some(i) = find(&line[at..], OPEN).map(|i| at + i) {
        let d = i + OPEN.len();
        let n = line[d..].iter().take_while(|b| b.is_ascii_digit()).count();
        if n > 0 && line.get(d + n) == Some(&b' ') {
            let v = line[d..d + n].iter().fold(0u64, |v, &b| {
                v.saturating_mul(10).saturating_add(u64::from(b - b'0'))
            });
            best = best.max(v);
            at = d + n + 1;
        } else {
            at = i + 1;
        }
    }
    best
}

/// The last `<!-- enforced_by:X -->` on a line: each marker read in turn, the loop stopping at an
/// opener with no close.
fn enforced(line: &[u8]) -> Option<&[u8]> {
    const OPEN: &[u8] = b"<!-- enforced_by:";
    let (mut s, mut last) = (line, None);
    while let Some(i) = find(s, OPEN) {
        let body = &s[i + OPEN.len()..];
        let Some(j) = find(body, b" -->") else { break };
        last = Some(&body[..j]);
        s = &body[j + 4..];
    }
    last
}

fn lower(s: &[u8]) -> impl Iterator<Item = u8> + '_ {
    s.iter().map(u8::to_ascii_lowercase)
}

/// Parse a lessons file. A day-group heading (`## DATE` over a `- ` bullet as its first text) is no
/// lesson: `head` marks its line and each top-level bullet under it is one, dated by the heading
/// when it has none. Under any other heading a bullet is body unless it opens as the module doc
/// says, so "- **Seen (DATE)**: x" stays body.
pub fn parse(src: &[u8]) -> Doc {
    let raw = lines(src);
    let mut ls: Vec<Lesson> = Vec::new();
    let mut own = Vec::with_capacity(raw.len());
    let mut head = vec![false; raw.len() + 1];
    let (mut cur, mut insec, mut day) = (0usize, false, false);
    let mut grp: Vec<u8> = Vec::new();
    // A dropped day heading's sigs stay on the lesson that takes its place, as the awk parser kept them.
    let mut carry: Vec<Vec<u8>> = Vec::new();
    for (i, line) in raw.iter().enumerate() {
        let nr = i + 1;
        if line.starts_with(b"# ") {
            (cur, insec, day) = (0, false, false);
            grp.clear();
        }
        if line.starts_with(b"## ") {
            grp.clear();
            cur = open(&mut ls, &line[3..], nr, &grp, &mut carry);
            insec = true;
            day = day_heading(line);
        }
        let bullet = line.starts_with(b"- ");
        if bullet && day {
            if let Some(h) = ls.pop() {
                head[h.start] = true;
                grp = h.date;
                carry = h.sigs;
                for o in own.iter_mut().skip(h.start - 1) {
                    *o = 0;
                }
            }
            (cur, insec, day) = (0, false, false);
        }
        if bullet && (!insec || dated_bullet(line)) {
            cur = open(&mut ls, &line[2..], nr, &grp, &mut carry);
        }
        if day && ls.last().is_some_and(|l| nr > l.start) && nonblank(line) {
            day = false;
        }
        own.push(cur);
        if cur == 0 {
            continue;
        }
        take(&mut ls[cur - 1], line, nr);
    }
    Doc { raw, own, head, ls }
}

/// Line `nr` of lesson `l`: its bytes, text and markers.
fn take(l: &mut Lesson, line: &[u8], nr: usize) {
    l.bytes += line.len() + 1;
    if nonblank(line) {
        l.end = nr;
    }
    l.text.push(b' ');
    l.text.extend(lower(line));
    if let Some(s) = sig(line) {
        l.sigs.push(s.to_vec());
    }
    l.swept = l.swept.max(seen_max(line));
    if let Some(e) = enforced(line) {
        l.enf = e.to_vec();
    }
    let hex8 = |k: &[u8]| k.len() == 8 && k.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    for k in markers(line, b"<!-- supersedes:", hex8) {
        l.sups.push(String::from_utf8_lossy(k).into_owned());
    }
}

/// Open lesson `t` at line `nr`: its key, its date (its own, else its day group's) and any sigs carried.
fn open(ls: &mut Vec<Lesson>, t: &[u8], nr: usize, grp: &[u8], carry: &mut Vec<Vec<u8>>) -> usize {
    ls.push(Lesson {
        title: t.to_vec(),
        start: nr,
        key: key_of(t),
        date: first_date(t).unwrap_or(grp).to_vec(),
        sigs: std::mem::take(carry),
        ..Lesson::default()
    });
    ls.len()
}

/// The correction chains, in file order: (corrector, target) for each key a lesson's supersedes
/// marker names and each other lesson that carries it (two lessons with one first line share a key),
/// target 0 when none does (the target was reworded, which changes its key, or archived).
pub(crate) fn chains(doc: &Doc) -> Vec<(usize, usize)> {
    let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, l) in doc.ls.iter().enumerate() {
        at.entry(l.key.as_str()).or_default().push(i + 1);
    }
    let mut out = Vec::new();
    for (i, l) in doc.ls.iter().enumerate() {
        let r = i + 1;
        for k in &l.sups {
            match at.get(k.as_str()) {
                None => out.push((r, 0)),
                Some(ts) => out.extend(ts.iter().filter(|&&t| t != r).map(|&t| (r, t))),
            }
        }
    }
    out
}

/// A lesson line cut to 200 bytes, never mid-rule: the last sentence end at least 100 in and within
/// 300, else the first within 400, else a word boundary at 197 with "...".
pub(crate) fn cut(s: &[u8]) -> Vec<u8> {
    if s.len() <= 200 {
        return s.to_vec();
    }
    let (mut p, mut q) = (0, 0);
    for i in 100..=s.len().min(400) {
        if !matches!(s[i - 1], b'.' | b'!' | b'?') {
            continue;
        }
        let mut j = i + 1;
        while j <= s.len() && matches!(s[j - 1], b'*' | b')' | b'`' | b'"') {
            j += 1;
        }
        if j <= s.len() && s[j - 1] != b' ' {
            continue;
        }
        let pre = &s[..i - 1];
        let word = &pre[pre.iter().rposition(|&b| is_sp(b)).map_or(0, |w| w + 1)..];
        let word: Vec<u8> = lower(word).collect();
        if matches!(&word[..], b"e.g" | b"i.e" | b"vs" | b"etc" | b"cf") {
            continue;
        }
        if i <= 300 {
            p = j - 1;
        } else if q == 0 {
            q = j - 1;
        }
    }
    if p > 0 || q > 0 {
        return s[..if p > 0 { p } else { q }].to_vec();
    }
    let mut c = s[..197].to_vec();
    if let Some(last) = c.iter().rposition(|&b| is_sp(b)) {
        let from = c[..last]
            .iter()
            .rposition(|&b| !is_sp(b))
            .map_or(0, |b| b + 1);
        c.truncate(from);
    }
    c.extend_from_slice(b"...");
    c
}

/// The line each lesson of a file starts on and its first line as a listing shows it, for
/// session_outcomes' seen marks.
pub fn starts(src: &[u8]) -> Vec<(usize, String)> {
    parse(src)
        .ls
        .iter()
        .map(|l| {
            (
                l.start,
                String::from_utf8_lossy(&l.title[..l.title.len().min(SHOWN)]).into_owned(),
            )
        })
        .collect()
}
