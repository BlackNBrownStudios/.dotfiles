//! The picker's reads of one shell file through its spans: [`touched`] the functions a diff
//! touches, [`naming`] the functions whose code names a word, [`calls`] whether a text calls a
//! name. Each reads the file as awk reads records ([`super::records`]); `None` means the whole
//! file (a top-level line, or a file [`Spans`] cannot read).

use super::code::{code, nocomment, prefixes, scan};
use super::span::Spans;
use super::{blank, records};
use std::collections::{BTreeSet, HashSet};

/// `^[[:space:]]*(#|$)`: a blank or comment line.
fn comment_or_blank(s: &[u8]) -> bool {
    matches!(s.iter().find(|c| !blank(**c)), None | Some(b'#'))
}

/// A line without its trailing comment, when the text before the ` #` has no backslash and no
/// open quote.
fn ntc(s: &[u8]) -> &[u8] {
    let Some(i) = s.windows(2).position(|w| blank(w[0]) && w[1] == b'#') else {
        return s;
    };
    let p = &s[..i];
    let odd = |q: u8| p.iter().filter(|c| **c == q).count() % 2 == 1;
    if p.contains(&b'\\') || odd(b'"') || odd(b'\'') {
        return s;
    }
    p
}

/// The leading integer of a hunk field less its sign (`-12,3` -> 12), as awk reads a number.
fn hunk_start(field: &[u8]) -> i64 {
    let digits = field.get(1..).unwrap_or_default();
    let k = digits.iter().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&digits[..k])
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(0)
}

struct Touch<'a> {
    sp: Spans,
    out: BTreeSet<String>,
    top: bool,
    /// The kept lines taken out and put in by the open hunk, with their line numbers.
    minus: Vec<(&'a [u8], i64)>,
    plus: Vec<(&'a [u8], i64)>,
}

impl Touch<'_> {
    fn mark(&mut self, f: usize, l: i64) {
        let sid = self.sp.line(f, l).sid;
        if self.sp.files[f].bad || sid == 0 {
            self.top = true;
            return;
        }
        self.out.extend(self.sp.names(sid).iter().cloned());
    }

    /// The code lines of a hunk are the touched ones unless the lines taken out and the lines put
    /// in differ only in their trailing comments.
    fn flush(&mut self) {
        let same = self.minus.len() == self.plus.len()
            && self.minus.iter().zip(&self.plus).all(|((m, mo), (p, pn))| {
                ntc(m) == ntc(p) && !self.sp.line(0, *mo).h && !self.sp.line(1, *pn).h
            });
        if !same {
            for (_, o) in std::mem::take(&mut self.minus) {
                self.mark(0, o);
            }
            for (_, n) in std::mem::take(&mut self.plus) {
                self.mark(1, n);
            }
        }
        self.minus.clear();
        self.plus.clear();
    }
}

/// The functions the `-U0` `diff` from `old` to `new` touches, sorted: none when every changed line
/// is a comment or blank, or one whose lines differ only in their trailing comments from the lines
/// they replace (ar-8506: a reworded comment on one default picked 178 unit files). `None`, the
/// whole file, when a changed line is top-level code or [`Spans`] cannot read either side.
pub fn touched(old: &[u8], new: &[u8], diff: &[u8]) -> Option<BTreeSet<String>> {
    let mut sp = Spans::default();
    for text in [old, new] {
        let f = sp.add_file();
        for l in records(text) {
            sp.span(f, l);
        }
    }
    sp.finish();
    let mut t = Touch {
        sp,
        out: BTreeSet::new(),
        top: false,
        minus: vec![],
        plus: vec![],
    };
    let (mut o, mut n, mut hunk) = (0i64, 0i64, false);
    for l in records(diff) {
        if l.starts_with(b"@@ ") {
            t.flush();
            let mut fields = l.split(|c| blank(*c)).filter(|w| !w.is_empty()).skip(1);
            o = hunk_start(fields.next().unwrap_or_default());
            n = hunk_start(fields.next().unwrap_or_default());
            hunk = true;
        } else if !hunk {
        } else if let Some(body) = l.strip_prefix(b"-") {
            if !comment_or_blank(body) || t.sp.line(0, o).h {
                t.minus.push((body, o));
            }
            o += 1;
        } else if let Some(body) = l.strip_prefix(b"+") {
            if !comment_or_blank(body) || t.sp.line(1, n).h {
                t.plus.push((body, n));
            }
            n += 1;
        }
    }
    t.flush();
    (!t.top).then_some(t.out)
}

/// Whether `w` occurs in `s` with no name character (`[A-Za-z0-9._-]`) on either side. After a
/// miss the search goes on past it, and a match at the start of the rest counts as bounded on
/// the left, as the awk it replaced read it.
pub(crate) fn bounded(mut s: &[u8], w: &[u8]) -> bool {
    let nm = |c: &u8| c.is_ascii_alphanumeric() || b"._-".contains(c);
    while let Some(k) = s.windows(w.len()).position(|x| x == w) {
        let left = k == 0 || !nm(&s[k - 1]);
        let right = s.get(k + w.len()).is_none_or(|c| !nm(c));
        if left && right {
            return true;
        }
        s = &s[k + w.len()..];
    }
    false
}

/// The functions of `text` whose code names one of `words`, sorted: a line in a heredoc or quote
/// is read whole, a comment line not at all, any other through [`code`]. `None`, the whole file,
/// when a top-level line names one or [`Spans`] cannot read the file.
pub fn naming(text: &[u8], words: &[&[u8]]) -> Option<BTreeSet<String>> {
    let words: Vec<&[u8]> = words.iter().copied().filter(|w| !w.is_empty()).collect();
    let mut sp = Spans::default();
    let f = sp.add_file();
    let mut hits = vec![];
    for (i, l) in records(text).into_iter().enumerate() {
        sp.span(f, l);
        let n = i as i64 + 1;
        let s = if sp.line(f, n).h {
            l.to_vec()
        } else if l.iter().find(|c| !blank(**c)) == Some(&b'#') {
            continue;
        } else {
            code(nocomment(l))
        };
        if words.iter().any(|w| bounded(&s, w)) {
            hits.push(n);
        }
    }
    sp.finish();
    if sp.files[f].bad {
        return None;
    }
    let mut out = BTreeSet::new();
    for n in hits {
        let sid = sp.line(f, n).sid;
        if sid == 0 {
            return None;
        }
        out.extend(sp.names(sid).iter().cloned());
    }
    Some(out)
}

/// Whether a line of `text` calls one of `names`: a word [`scan`] finds in its [`code`], or a
/// name built at run time from a prefix of one ([`prefixes`]).
pub fn calls(text: &[u8], names: &[&[u8]]) -> bool {
    let mut t = HashSet::new();
    let mut p = HashSet::new();
    for n in names.iter().filter(|n| !n.is_empty()) {
        t.insert(n.to_vec());
        prefixes(n, &mut p);
    }
    records(text).into_iter().any(|l| {
        let (mut c, mut b) = (HashSet::new(), HashSet::new());
        scan(&code(nocomment(l)), &mut c, &mut b);
        c.iter().any(|w| t.contains(w)) || b.iter().any(|w| p.contains(w))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> Option<BTreeSet<String>> {
        Some(v.iter().map(|s| s.to_string()).collect())
    }

    const OLD: &str = "x=1\nf() {\n  echo a\n}\ng() {\n  echo b # note\n}\n";

    #[test]
    fn a_changed_body_line_touches_its_function() {
        let new = "x=1\nf() {\n  echo A\n}\ng() {\n  echo b # note\n}\n";
        let diff =
            "diff --git a/l b/l\n--- a/l\n+++ b/l\n@@ -3 +3 @@ f() {\n-  echo a\n+  echo A\n";
        assert_eq!(
            touched(OLD.as_bytes(), new.as_bytes(), diff.as_bytes()),
            set(&["f"])
        );
    }

    #[test]
    fn a_reworded_trailing_comment_or_a_comment_line_touches_nothing() {
        let new = "x=1\nf() {\n  echo a\n}\ng() {\n  echo b # other\n}\n";
        let diff = "@@ -6 +6 @@ g() {\n-  echo b # note\n+  echo b # other\n";
        assert_eq!(
            touched(OLD.as_bytes(), new.as_bytes(), diff.as_bytes()),
            set(&[])
        );
        let diff = "@@ -2,0 +3 @@\n+  # added\n";
        assert_eq!(
            touched(OLD.as_bytes(), OLD.as_bytes(), diff.as_bytes()),
            set(&[])
        );
    }

    #[test]
    fn a_top_level_line_or_an_unreadable_side_is_the_whole_file() {
        let new = "x=2\nf() {\n  echo a\n}\ng() {\n  echo b # note\n}\n";
        let diff = "@@ -1 +1 @@\n-x=1\n+x=2\n";
        assert_eq!(
            touched(OLD.as_bytes(), new.as_bytes(), diff.as_bytes()),
            None
        );
        let bad = "f() {\n  echo \"open\n";
        let diff = "@@ -2 +2 @@\n-  echo a\n+  echo \"open\n";
        assert_eq!(
            touched(OLD.as_bytes(), bad.as_bytes(), diff.as_bytes()),
            None
        );
    }

    #[test]
    fn naming_reads_code_not_data() {
        let text = "f() {\n  stub_a x\n}\ng() {\n  echo \"stub_a is a word\"\n  # stub_a\n}\nh() { stub_ab; }\n";
        assert_eq!(naming(text.as_bytes(), &[b"stub_a"]), set(&["f"]));
        assert_eq!(naming(b"stub_a\n", &[b"stub_a"]), None);
        assert_eq!(naming(b"f() {\n", &[b"zz"]), None);
    }

    #[test]
    fn bounded_keeps_the_awk_quirk_after_a_miss() {
        assert!(bounded(b"a b", b"b"));
        assert!(!bounded(b"ab", b"b"));
        // After the miss at "bb"'s first b, the second b starts the rest, so it counts as bounded.
        assert!(bounded(b"xbb", b"b"));
        assert!(!bounded(b"b.x", b"b"));
    }

    #[test]
    fn calls_finds_a_word_or_a_built_name_and_not_a_json_string() {
        assert!(calls(b"run gate x\n", &[b"gate"]));
        assert!(!calls(b"assert '{\"gate\":\"\"}'\n", &[b"gate"]));
        assert!(calls(b"\"cmd_$v\"\n", &[b"cmd_effect"]));
        assert!(!calls(b"", &[b"gate"]));
        assert!(!calls(b"gate\n", &[]));
    }
}
