//! A shell line read as code: [`nocomment`] cuts a trailing comment, [`code`] blanks the words that
//! call nothing, [`scan`] collects the words that can call a function, [`prefixes`] the names a
//! word built at run time can reach. Bytes, as [`super::uncomment`] reads them.

use super::blank;
use std::collections::HashSet;

/// The byte at `k`, 0 past the end (no byte compared here is NUL).
fn at(s: &[u8], k: usize) -> u8 {
    s.get(k).copied().unwrap_or(0)
}

/// What may lead a `#` that starts a comment: a blank or `;&|(`.
fn sep(c: u8) -> bool {
    blank(c) || b";&|(".contains(&c)
}

fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// A function or command name character: `[A-Za-z0-9_:.-]`.
fn tok(c: u8) -> bool {
    ident(c) || b":.-".contains(&c)
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`: a variable name.
fn is_name(w: &[u8]) -> bool {
    w.first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && w.iter().all(|c| ident(*c))
}

/// The line without a trailing comment: a `#` after a blank or separator outside quotes. A word
/// in one is prose (`. session-outcomes.sh   # forge_canonical, so_forgejo_*`).
pub fn nocomment(s: &[u8]) -> &[u8] {
    let mut q = 0u8;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'\\' {
            i += 2;
            continue;
        }
        if q != 0 {
            if c == q {
                q = 0;
            }
        } else if c == b'"' || c == b'\'' {
            q = c;
        } else if c == b'#' && (i == 0 || sep(s[i - 1])) {
            return &s[..i];
        }
        i += 1;
    }
    s
}

/// Whether a line can run the text of its quotes: a `$(`, a backtick, or [`execs`].
pub fn runs(s: &[u8]) -> bool {
    s.windows(2).any(|w| w == b"$(") || s.contains(&b'`') || execs(s)
}

/// Whether the line hands a string to a shell to run (trap, eval, `-c`), so its quotes are code.
/// A `-c` counts after a shell, flock, su or script word only: `jq -c`, `stat -c` and `wc -c` run
/// none; a line led by a `-c` that opens a quote continues a command it cannot see, so it counts too.
pub fn execs(s: &[u8]) -> bool {
    let n = s.len();
    for i in 0..n {
        let lead = i == 0 || sep(s[i - 1]);
        for kw in [&b"trap"[..], b"eval"] {
            if lead && s[i..].starts_with(kw) && blank(at(s, i + 4)) {
                return true;
            }
        }
        if i > 0 && (tok(s[i - 1]) && s[i - 1] != b':') {
            continue;
        }
        for kw in [
            &b"bash"[..],
            b"zsh",
            b"dash",
            b"ksh",
            b"sh",
            b"flock",
            b"su",
            b"script",
        ] {
            if s[i..].starts_with(kw) && blank(at(s, i + kw.len())) && dash_c(s, i + kw.len() + 1) {
                return true;
            }
        }
    }
    // A line led by a `-c` that opens a quote.
    let mut j = super::span::skip_blank(s, 0);
    if at(s, j) == b'-' {
        j += 1;
        let k = j + s[j..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        if k > j && s[k - 1] == b'c' && blank(at(s, k)) {
            let m = super::span::skip_blank(s, k);
            return matches!(at(s, m), b'"' | b'\'');
        }
    }
    false
}

/// From `from` up to the first `|;&`: a `-` whose run of letters ends in `c` before a blank or the end.
fn dash_c(s: &[u8], from: usize) -> bool {
    let end = s[from.min(s.len())..]
        .iter()
        .position(|c| b"|;&".contains(c))
        .map_or(s.len(), |p| from + p);
    (from..end).any(|m| {
        if s[m] != b'-' {
            return false;
        }
        let r = m
            + 1
            + s[m + 1..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic())
                .count();
        r > m + 1 && s[r - 1] == b'c' && (r == s.len() || blank(s[r]))
    })
}

/// The length of the variable after a `$` at the start of `r`: `{...}` or a run of `[A-Za-z0-9_@*#?!-]`.
fn var_len(r: &[u8]) -> Option<usize> {
    if r.first() == Some(&b'{') {
        return r[1..].iter().position(|c| *c == b'}').map(|p| p + 2);
    }
    let k = r
        .iter()
        .take_while(|c| ident(**c) || b"@*#?!-".contains(c))
        .count();
    (k > 0).then_some(k)
}

/// `^[A-Za-z][A-Za-z0-9_.]*-[A-Za-z0-9_.-]*$` over a run of name characters: a hyphenated command,
/// as no function here is, so another process.
fn hyphenated(w: &[u8]) -> bool {
    w.first().is_some_and(|c| c.is_ascii_alphabetic()) && w.contains(&b'-') && !w.contains(&b':')
}

/// The line with the words that call nothing blanked (ar-9354). Those are: a word in a quote that
/// holds a blank (an open one to the end of the line), which is data (an assignment, an echo, a jq
/// program), or a `"` (JSON: `{"a":"b"}` in a single quote, `\"a\"` in a double one); a name a
/// declaration or read lists; an argument of a command whose name holds a `-`, as no function here
/// does, so it is another process (`agent-queue gate`); and the rest of a line from a word led by
/// `{"`, `[{` or `["`, which no shell brace group, test, glob arm (`[nN]*)`) or subscript (`[k]=f`)
/// is (a JSON line, js). A quote of one word stays, as a callback name or a built one ("cmd_$verb")
/// is; a `$(`, `<(` or `>(` starts a command of its own, in a quote too. A line with a backtick,
/// trap, eval or -c is left whole.
pub fn code(s: &[u8]) -> Vec<u8> {
    if s.contains(&b'`') || execs(s) {
        return s.to_vec();
    }
    let mut r = Reader {
        s,
        o: Vec::with_capacity(s.len()),
        q: 0,
        qd: false,
        cp: true,
        md: 0,
        iv: false,
        pd: 0,
        js: false,
        stack: Vec::new(),
    };
    let mut i = 0;
    while i < s.len() {
        i = r.step(i);
    }
    r.o
}

/// The state [`code`] carries along a line.
struct Reader<'a> {
    s: &'a [u8],
    o: Vec<u8>,
    /// The open quote (0 for none) and whether its text is data (it holds a blank or a `"`).
    q: u8,
    qd: bool,
    /// At a command's position, before its name.
    cp: bool,
    /// The command's mode: 0 plain, 1 a declaration or read (its names are data), 2 another process.
    md: u8,
    /// In an assignment's value.
    iv: bool,
    /// The depth of plain `(` in the current command substitution.
    pd: usize,
    /// In a JSON line.
    js: bool,
    /// What each open `$(` hides: the quote, its data mark, the mode, the paren depth and the js mark.
    stack: Vec<(u8, bool, u8, usize, bool)>,
}

impl Reader<'_> {
    /// Reads the byte or run at `i`; returns where the next read starts.
    fn step(&mut self, i: usize) -> usize {
        let (s, c) = (self.s, self.s[i]);
        if self.q == b'\'' {
            if c == self.q {
                self.q = 0;
            }
            let blanked = (self.qd || self.md == 2) && ident(c);
            self.o.push(if blanked { b' ' } else { c });
            return i + 1;
        }
        if c == b'\\' {
            self.o.extend_from_slice(&s[i..(i + 2).min(s.len())]);
            return i + 2;
        }
        if self.q != 0 && c == self.q {
            self.q = 0;
            self.o.push(c);
            return i + 1;
        }
        if self.q == 0 && (c == b'"' || c == b'\'') {
            self.open_quote(i, c);
            return i + 1;
        }
        if (c == b'$' || (self.q == 0 && (c == b'<' || c == b'>')))
            && at(s, i + 1) == b'('
            && at(s, i + 2) != b'('
        {
            self.stack
                .push((self.q, self.qd, self.md, self.pd, self.js));
            (self.q, self.md, self.cp, self.iv, self.pd, self.js) = (0, 0, true, false, 0, false);
            self.o.extend_from_slice(&[c, b'(']);
            return i + 2;
        }
        if c == b'$' {
            if let Some(len) = var_len(&s[i + 1..]) {
                if !(self.md == 2 || (self.q != 0 && self.qd)) {
                    self.o.extend_from_slice(&s[i..i + 1 + len]);
                }
                if self.cp && self.q == 0 && !self.iv {
                    self.cp = false;
                    self.md = 0;
                }
                return i + len + 1;
            }
        }
        let len = s[i..].iter().take_while(|c| tok(**c)).count();
        if len > 0 {
            self.word(i, len);
            return i + len;
        }
        if self.q == 0 {
            self.punct(i, c);
        }
        self.o.push(c);
        i + 1
    }

    /// A quote opens at `i`: its text is data when it holds a blank or a `"` before it closes (or a
    /// `$(` in a double quote starts a command).
    fn open_quote(&mut self, i: usize, c: u8) {
        let r = &self.s[i + 1..];
        let mut j = 0;
        while j < r.len() {
            if r[j] == b'\\' && c == b'"' {
                j += 1;
            } else if r[j] == c || (c == b'"' && r[j..].starts_with(b"$(")) {
                break;
            }
            j += 1;
        }
        self.q = c;
        self.qd = r[..j.min(r.len())].iter().any(|b| blank(*b) || *b == b'"');
        if self.cp && !self.iv {
            self.cp = false;
            self.md = 0;
        }
        self.o.push(c);
    }

    /// The run of name characters at `i`, `len` long.
    fn word(&mut self, i: usize, len: usize) {
        let s = self.s;
        let w = &s[i..i + len];
        let a = at(s, i + len);
        if self.q != 0 {
            if !(self.qd || self.md == 2) {
                self.o.extend_from_slice(w);
            }
        } else if self.iv {
            self.o.extend_from_slice(w);
        } else if self.cp && (a == b'=' || (a == b'+' && at(s, i + len + 1) == b'=')) && is_name(w)
        {
            self.o.extend_from_slice(w);
            self.iv = true;
        } else if self.cp {
            self.o.extend_from_slice(w);
            self.command(w);
        } else if !(self.md == 2 || (self.md == 1 && a != b'=' && is_name(w))) {
            self.o.extend_from_slice(w);
        }
    }

    /// The word `w` at a command's position: a keyword keeps the position, a name sets the mode.
    fn command(&mut self, w: &[u8]) {
        const KEYWORDS: [&[u8]; 8] = [
            b"if", b"then", b"do", b"else", b"elif", b"while", b"until", b"time",
        ];
        const DECLARE: [&[u8]; 7] = [
            b"local",
            b"declare",
            b"typeset",
            b"readonly",
            b"export",
            b"unset",
            b"read",
        ];
        if KEYWORDS.contains(&w) {
            return;
        }
        self.cp = false;
        self.md = if DECLARE.contains(&w) {
            1
        } else if hyphenated(w) {
            2
        } else {
            0
        };
    }

    /// A byte outside quotes that is no name character: a blank, a separator, a paren or JSON.
    fn punct(&mut self, i: usize, c: u8) {
        let r = &self.s[i..];
        if blank(c) {
            self.iv = false;
        } else if self.js && (c == b'{' || c == b'}') {
        } else if self.cp
            && !self.iv
            && (r.starts_with(b"{\"") || r.starts_with(b"[{") || r.starts_with(b"[\""))
        {
            (self.js, self.cp, self.md) = (true, false, 2);
        } else if b";&|{}".contains(&c) {
            (self.cp, self.md, self.iv, self.js) = (true, 0, false, false);
        } else if c == b'(' {
            self.pd += 1;
            (self.cp, self.md, self.iv) = (true, 0, false);
        } else if c == b')' {
            if self.pd > 0 {
                self.pd -= 1;
                self.md = 0;
            } else if let Some(top) = self.stack.pop() {
                (self.q, self.qd, self.md, self.pd, self.js) = top;
                self.iv = false;
            }
            self.cp = false;
        }
    }
}

/// Adds each word of `s` that can call a function to `calls`: a run of name characters not after a
/// `/` or `$` (a path, a variable) and not before a `/` or `=` (a path, an assignment), or the word
/// of a `${name:-word}`; a word just before a `$` also goes in `built`, a name built at run time
/// (`"cmd_$v"`).
pub fn scan(s: &[u8], calls: &mut HashSet<Vec<u8>>, built: &mut HashSet<Vec<u8>>) {
    let mut i = 0;
    while i < s.len() {
        if !tok(s[i]) {
            i += 1;
            continue;
        }
        let st = i;
        while i < s.len() && tok(s[i]) {
            i += 1;
        }
        let mut t = &s[st..i];
        let b = if st >= 1 { s[st - 1] } else { 0 };
        let a = at(s, i);
        // ${name:-word} and its kin: the word after the operator is a name the expansion can run.
        if b == b'{' && st >= 2 && s[st - 2] == b'$' {
            match op_len(t) {
                Some(l) => t = &t[l..],
                None => continue,
            }
        }
        if b == b'/'
            || b == b'$'
            || !t
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            continue;
        }
        if a != b'/' && a != b'=' {
            calls.insert(t.to_vec());
        }
        if a == b'$' {
            built.insert(t.to_vec());
        }
    }
}

/// The length of `^[A-Za-z0-9_]+:?[-=+?]` at the start of `t`.
fn op_len(t: &[u8]) -> Option<usize> {
    let mut k = t.iter().take_while(|c| ident(**c)).count();
    if k == 0 {
        return None;
    }
    if t.get(k) == Some(&b':') {
        k += 1;
    }
    matches!(t.get(k), Some(b'-' | b'=' | b'+' | b'?')).then_some(k + 1)
}

/// Adds each prefix of `n` that ends in `_` or `-` after a letter, so a touched `cmd_effect` is
/// called by `"cmd_$v"`.
pub fn prefixes(n: &[u8], arr: &mut HashSet<Vec<u8>>) {
    for i in 3..n.len() {
        if matches!(n[i - 1], b'_' | b'-') && n[..i].iter().any(|c| c.is_ascii_alphabetic()) {
            arr.insert(n[..i].to_vec());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> String {
        String::from_utf8(code(s.as_bytes())).unwrap()
    }

    fn calls(s: &str) -> Vec<String> {
        let (mut c, mut b) = (HashSet::new(), HashSet::new());
        scan(s.as_bytes(), &mut c, &mut b);
        let mut v: Vec<String> = c
            .into_iter()
            .map(|w| String::from_utf8(w).unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn nocomment_cuts_at_a_hash_after_a_separator_outside_quotes() {
        assert_eq!(nocomment(b"f x # c"), b"f x ");
        assert_eq!(nocomment(b"#c"), b"");
        assert_eq!(nocomment(b"f 'a # b' #c"), b"f 'a # b' ");
        assert_eq!(nocomment(b"echo ${#x};# c"), b"echo ${#x};");
        // A backslash hides the next byte inside single quotes too, as the awk read it.
        assert_eq!(nocomment(b"f 'a\\' # b'"), b"f 'a\\' # b'");
    }

    #[test]
    fn execs_and_runs() {
        assert!(execs(b"trap 'f' EXIT"));
        assert!(execs(b"x; eval \"$y\""));
        assert!(execs(b"bash -c 'f'"));
        assert!(execs(b"/bin/sh -ec \"f\""));
        assert!(execs(b"flock -n 9 -c f"));
        assert!(execs(b"  -c 'f x'"));
        assert!(!execs(b"jq -c ."));
        assert!(!execs(b"wc -c <f"));
        assert!(!execs(b"bash x | wc -c"));
        assert!(!execs(b"mytrap f"));
        assert!(!execs(b"sudo -c f"));
        assert!(runs(b"x=$(f)"));
        assert!(runs(b"x=`f`"));
        assert!(!runs(b"x=f"));
    }

    #[test]
    fn code_blanks_data_words() {
        // A multi-word quote is data, a one-word quote stays.
        assert_eq!(c("echo \"run gate now\" 'f'"), "echo \"  \" 'f'");
        // Single-quoted data words go to blanks, one a byte.
        assert_eq!(c("x='a b'"), "x='   '");
        // The arguments of a hyphenated command, and the names local lists.
        assert_eq!(
            c("agent-queue gate x; local a b=c"),
            "agent-queue  ; local  b="
        );
        // A JSON line from its first `{"`.
        assert_eq!(
            c("[ \"$x\" = '{\"gate\":1}' ]"),
            "[ \"$x\" = '{\"    \": }' ]"
        );
        assert_eq!(c("{\"a\": f}"), "{\"\" }");
        // A command substitution is a command of its own, in a quote too.
        assert_eq!(c("echo \"a $(f x) b\""), "echo \" $(f x) \"");
        // A backtick or eval leaves the line whole.
        assert_eq!(c("eval \"f x\""), "eval \"f x\"");
    }

    #[test]
    fn code_keeps_assignments_and_keywords() {
        assert_eq!(c("if f; then x=1 g; fi"), "if f; then x=1 g; fi");
        assert_eq!(c("a+=b c"), "a+=b c");
        assert_eq!(c("v=$y f"), "v=$y f");
        assert_eq!(c("x=( a b )"), "x=( a b )");
    }

    #[test]
    fn scan_takes_call_words_and_the_word_of_an_expansion() {
        assert_eq!(calls("f a/b /c $d e= ${g:-h} ${i}"), ["f", "h"]);
        assert_eq!(calls("${x:=y-z}"), ["y-z"]);
        let (mut c, mut b) = (HashSet::new(), HashSet::new());
        scan(b"\"cmd_$verb\"", &mut c, &mut b);
        assert!(b.contains(&b"cmd_"[..]) && c.contains(&b"cmd_"[..]));
    }

    #[test]
    fn prefixes_end_in_a_separator_after_a_letter() {
        let mut p = HashSet::new();
        prefixes(b"cmd_effect-x", &mut p);
        let mut v: Vec<_> = p
            .into_iter()
            .map(|w| String::from_utf8(w).unwrap())
            .collect();
        v.sort();
        assert_eq!(v, ["cmd_", "cmd_effect-"]);
        let mut p = HashSet::new();
        prefixes(b"__x", &mut p);
        prefixes(b"a_", &mut p);
        assert!(p.is_empty());
    }
}
