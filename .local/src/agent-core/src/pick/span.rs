//! The function spans of a shell file, read one line at a time ([`Spans::span`]): which function
//! each line sits in, the names defined there (a nested definition's name joins its outer one's),
//! and whether a file reads that way at all. A file is `bad` when a column-0 definition sits inside
//! an open one (a body closed by an indented brace), when a definition, a heredoc or a quote is left
//! open at the end ([`Spans::finish`]), or when two heredocs open on one line. The lexer carries the
//! open quotes across lines, so [`Line::h`] marks a line that starts in a heredoc's body or inside a
//! quote, where a `#` or a blank line is data and no definition starts, and [`Line::ql`] one that
//! starts inside any of them or a `$( )`, which goes on a statement; a `<<` on a line with `((` is a
//! shift, not a heredoc. A definition starts at column 0; one indented outside a function (inside an
//! `if`) is top-level code. Bytes, as [`super::uncomment`] reads them.

use super::blank;

/// What the reader knows about one line.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Line {
    /// The function id the line sits in (1-based, an index into [`Spans::fname`] plus one), 0 for top-level code.
    pub sid: usize,
    /// The line starts in a heredoc's body or inside a quote.
    pub h: bool,
    /// The line starts inside a heredoc, a quote or a `$( )`.
    pub ql: bool,
    /// The 1-based column of the `#` that starts the line's trailing comment, 0 for none.
    pub cc: usize,
}

#[derive(Default)]
pub struct File {
    /// The quote stack after the last line, one byte a level: the quote, `a` for an ANSI-C `$'`, `(` for `$(`.
    qs: Vec<u8>,
    /// The word of the open heredoc, and whether it strips leading tabs (`<<-`).
    hw: Option<Vec<u8>>,
    hs: bool,
    /// The id of the open definition, 0 outside one.
    cur: usize,
    pub bad: bool,
    pub lines: Vec<Line>,
}

impl File {
    /// The quote stack after the last line read.
    pub fn quotes(&self) -> &[u8] {
        &self.qs
    }

    /// Whether the last line read leaves a heredoc open (one with an empty word reads as none, as awk's `hw` did).
    pub fn in_heredoc(&self) -> bool {
        self.hw.as_ref().is_some_and(|w| !w.is_empty())
    }
}

/// The reader over one or more files, with function ids shared across them in the order read.
#[derive(Default)]
pub struct Spans {
    pub files: Vec<File>,
    /// The names each function id defines, id 1 first.
    pub fname: Vec<Vec<String>>,
    /// The file index each function id sits in.
    pub ffile: Vec<usize>,
}

impl Spans {
    /// A new file to read; its index is what [`Spans::span`] takes.
    pub fn add_file(&mut self) -> usize {
        self.files.push(File::default());
        self.files.len() - 1
    }

    /// Reads the next line of file `f`.
    pub fn span(&mut self, f: usize, s: &[u8]) {
        let fs = &mut self.files[f];
        let mut line = Line::default();
        if let Some(hw) = &fs.hw {
            let w = if fs.hs { trim_tabs(s) } else { s };
            if w == hw.as_slice() {
                fs.hw = None;
            }
            line.h = true;
            line.ql = true;
            line.sid = fs.cur;
            fs.lines.push(line);
            return;
        }
        let open = fs.qs.last().copied();
        line.cc = lex(fs, s);
        if let Some(q) = open {
            line.h = q != b'(';
            line.ql = true;
            line.sid = fs.cur;
            fs.lines.push(line);
            return;
        }
        let h = hdr(s);
        let indented = s.first().is_some_and(|c| blank(*c));
        if fs.cur != 0 {
            if let Some((name, _)) = h {
                if indented {
                    self.fname[fs.cur - 1].push(name);
                } else {
                    fs.bad = true;
                }
            }
            line.sid = fs.cur;
            if matches!(s.first(), Some(b'}' | b')')) {
                fs.cur = 0;
            }
            fs.lines.push(line);
            return;
        }
        if let Some((name, end)) = h.filter(|_| !indented) {
            self.fname.push(vec![name]);
            self.ffile.push(f);
            let id = self.fname.len();
            line.sid = id;
            fs.cur = if one_line_body(cut_comment(&s[end..])) {
                0
            } else {
                id
            };
        }
        fs.lines.push(line);
    }

    /// Marks bad each file that ends inside a definition, a heredoc or a quote.
    pub fn finish(&mut self) {
        for fs in &mut self.files {
            if fs.cur != 0 || fs.hw.is_some() || !fs.qs.is_empty() {
                fs.bad = true;
            }
        }
    }

    /// Line `n` (1-based) of file `f`, the default for one out of range.
    pub fn line(&self, f: usize, n: i64) -> Line {
        usize::try_from(n - 1)
            .ok()
            .and_then(|i| self.files[f].lines.get(i))
            .copied()
            .unwrap_or_default()
    }

    /// The names function `id` (1-based) defines.
    pub fn names(&self, id: usize) -> &[String] {
        &self.fname[id - 1]
    }
}

/// `s` without its leading tabs.
fn trim_tabs(s: &[u8]) -> &[u8] {
    let k = s.iter().take_while(|c| **c == b'\t').count();
    &s[k..]
}

/// The first index at or after `i` that is not blank.
pub(crate) fn skip_blank(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && blank(s[i]) {
        i += 1;
    }
    i
}

/// Lexes one line into the quote stack and the open heredoc; returns the 1-based column of a `#`
/// after a blank or separator in code, which ends the line, or 0.
fn lex(fs: &mut File, s: &[u8]) -> usize {
    let mut q = std::mem::take(&mut fs.qs);
    let n = s.len();
    let double = s.windows(2).any(|w| w == b"((");
    let mut cc = 0;
    let mut i = 0;
    while i < n {
        let c = s[i];
        let t = q.last().copied();
        let prev = if i > 0 { Some(s[i - 1]) } else { None };
        if t == Some(b'\'') {
            if c == b'\'' {
                q.pop();
            }
        } else if c == b'\\' {
            i += 1;
        } else if t == Some(b'a') {
            if c == b'\'' {
                q.pop();
            }
        } else if c == b'$' && s.get(i + 1) == Some(&b'(') {
            q.push(b'(');
            i += 1;
        } else if t == Some(b'"') {
            if c == b'"' {
                q.pop();
            }
        } else if c == b'"' {
            q.push(c);
        } else if c == b'\'' {
            q.push(if prev == Some(b'$') { b'a' } else { b'\'' });
        } else if t == Some(b'(') && c == b'(' {
            q.push(b'(');
        } else if t == Some(b'(') && c == b')' {
            q.pop();
        } else if c == b'#' && prev.is_none_or(|p| blank(p) || b";&|(".contains(&p)) {
            cc = i + 1;
            break;
        } else if c == b'<' && prev != Some(b'<') && !double {
            if let Some(len) = heredoc(&s[i..]) {
                if fs.hw.is_some() {
                    fs.bad = true;
                }
                let w = &s[i + 2..i + len];
                fs.hs = w.first() == Some(&b'-');
                fs.hw = Some(heredoc_word(w).to_vec());
                i += len - 1;
            }
        }
        i += 1;
    }
    fs.qs = q;
    cc
}

/// The length of `<<-? word` at the start of `r`: `<<`, an optional `-`, blanks, an optional
/// quote or backslash, a name, an optional closing quote.
fn heredoc(r: &[u8]) -> Option<usize> {
    if !r.starts_with(b"<<") {
        return None;
    }
    let mut j = 2;
    if r.get(j) == Some(&b'-') {
        j += 1;
    }
    j = skip_blank(r, j);
    if matches!(r.get(j), Some(b'"' | b'\'' | b'\\')) {
        j += 1;
    }
    if !r
        .get(j)
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return None;
    }
    j += 1;
    while r
        .get(j)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        j += 1;
    }
    if matches!(r.get(j), Some(b'"' | b'\'')) {
        j += 1;
    }
    Some(j)
}

/// The word a heredoc closes on, from the text after its `<<`.
fn heredoc_word(w: &[u8]) -> &[u8] {
    let mut a = usize::from(w.first() == Some(&b'-'));
    a = skip_blank(w, a);
    if matches!(w.get(a), Some(b'"' | b'\'' | b'\\')) {
        a += 1;
    }
    let w = &w[a..];
    match w.last() {
        Some(b'"' | b'\'') => &w[..w.len() - 1],
        _ => w,
    }
}

/// The end of a function name that starts at `j`: a letter or `_`, then letters, digits, `_:.-`.
fn name_end(s: &[u8], j: usize) -> Option<usize> {
    if !s
        .get(j)
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return None;
    }
    let mut e = j + 1;
    while s
        .get(e)
        .is_some_and(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(c))
    {
        e += 1;
    }
    Some(e)
}

/// After the blanks at `i`, the index past `function` and its blanks, when the keyword is there.
fn keyword(s: &[u8], i: usize) -> Option<usize> {
    let i = skip_blank(s, i);
    (s[i..].starts_with(b"function") && s.get(i + 8).is_some_and(|c| blank(*c)))
        .then(|| skip_blank(s, i + 8))
}

/// The name a line defines and where its header ends, or None: `name ()`, `function name ()` or
/// `function name`, followed by blanks and a `{`, a `(` or the end of the line.
pub(crate) fn hdr(s: &[u8]) -> Option<(String, usize)> {
    let i0 = skip_blank(s, 0);
    let kw = keyword(s, 0);
    let paren = |j: usize| -> Option<usize> {
        let k = skip_blank(s, name_end(s, j)?);
        s[k..].starts_with(b"()").then_some(k + 2)
    };
    let end = match (kw.and_then(paren), paren(i0)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
    .or_else(|| kw.and_then(|j| name_end(s, j)))?;
    let k = skip_blank(s, end);
    if !(k == s.len() || s[k] == b'{' || s[k] == b'(') {
        return None;
    }
    let mut m = &s[keyword(&s[..end], 0).unwrap_or_else(|| skip_blank(s, 0))..end];
    if let Some(head) = m.strip_suffix(b"()") {
        let mut e = head.len();
        while e > 0 && blank(head[e - 1]) {
            e -= 1;
        }
        m = &head[..e];
    }
    (!m.is_empty())
        .then(|| String::from_utf8_lossy(m).into_owned())
        .map(|name| (name, end))
}

/// `r` up to its first run of blanks followed by a `#`.
fn cut_comment(r: &[u8]) -> &[u8] {
    let mut i = 0;
    while i < r.len() {
        if blank(r[i]) {
            let j = skip_blank(r, i);
            if r.get(j) == Some(&b'#') {
                return &r[..i];
            }
            i = j;
        } else {
            i += 1;
        }
    }
    r
}

/// Whether the rest of a header line holds the whole body: it opens with `{` or `(` and ends with
/// `}` or `)`, then an optional `;`.
fn one_line_body(r: &[u8]) -> bool {
    let t = &r[skip_blank(r, 0)..];
    if !matches!(t.first(), Some(b'{' | b'(')) {
        return false;
    }
    let mut e = t.len();
    while e > 0 && blank(t[e - 1]) {
        e -= 1;
    }
    if e > 0 && t[e - 1] == b';' {
        e -= 1;
        while e > 0 && blank(t[e - 1]) {
            e -= 1;
        }
    }
    e >= 2 && matches!(t[e - 1], b'}' | b')')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Spans {
        let mut sp = Spans::default();
        let f = sp.add_file();
        for l in text.lines() {
            sp.span(f, l.as_bytes());
        }
        sp.finish();
        sp
    }

    fn sids(sp: &Spans) -> Vec<usize> {
        sp.files[0].lines.iter().map(|l| l.sid).collect()
    }

    #[test]
    fn hdr_reads_the_three_header_forms() {
        assert_eq!(hdr(b"f() {").map(|h| h.0), Some("f".into()));
        assert_eq!(hdr(b"function g {").map(|h| h.0), Some("g".into()));
        assert_eq!(
            hdr(b"function  h_1.x:y-z ()(").map(|h| h.0),
            Some("h_1.x:y-z".into())
        );
        assert_eq!(hdr(b"  k ()").map(|h| h.0), Some("k".into()));
        assert_eq!(hdr(b"f() x"), None);
        assert_eq!(hdr(b"echo f"), None);
        // `function ()` reads as a name `function`, which the keyword strip empties: no header.
        assert_eq!(hdr(b"function ()"), None);
        assert_eq!(hdr(b"functionx() {").map(|h| h.0), Some("functionx".into()));
    }

    #[test]
    fn functions_take_their_lines_and_nested_names_join() {
        let sp = read("a=1\nf() {\n  g() { :; }\n  echo\n}\nh() { :; }\nx\n");
        assert_eq!(sids(&sp), [0, 1, 1, 1, 1, 2, 0]);
        assert_eq!(sp.names(1), ["f", "g"]);
        assert_eq!(sp.names(2), ["h"]);
        assert!(!sp.files[0].bad);
    }

    #[test]
    fn a_column_0_definition_inside_an_open_one_is_bad() {
        assert!(read("f() {\ng() {\n}\n").files[0].bad);
        assert!(read("f() {\n  :\n").files[0].bad);
    }

    #[test]
    fn heredocs_and_quotes_carry_across_lines() {
        let sp = read("f() {\n  cat <<-'EOF'\n\t}\n\tEOF\n  x=\"a\nb\"\n  y=$(\n  z)\n}\n");
        let l = &sp.files[0].lines;
        assert_eq!(sids(&sp), [1; 9]);
        assert!(l[2].h && l[2].ql && l[3].h);
        assert!(!l[4].h && l[5].h && l[5].ql);
        assert!(!l[6].h && !l[7].h && l[7].ql);
        assert!(!sp.files[0].bad);
        assert!(read("cat <<EOF\nx\n").files[0].bad);
        assert!(read("x='open\n").files[0].bad);
        assert!(read("cat <<A <<B\nA\nB\n").files[0].bad);
    }

    #[test]
    fn a_comment_column_and_a_shift_are_not_heredocs() {
        let sp = read("x=$((1 <<2)) # c\nf() { :; } # t\n");
        assert_eq!(sp.files[0].lines[0].cc, 14);
        assert!(!sp.files[0].bad);
        assert_eq!(sids(&sp), [0, 1]);
        // A ` #` after the body does not keep the definition open.
        assert_eq!(sp.files[0].lines[1].cc, 12);
    }

    #[test]
    fn ansi_c_quotes_take_a_backslash_and_single_quotes_do_not() {
        let sp = read("x=$'a\\'b'\ny='c\\'\nf() { :; }\n");
        assert!(!sp.files[0].bad);
        assert_eq!(sids(&sp), [0, 0, 1]);
    }
}
