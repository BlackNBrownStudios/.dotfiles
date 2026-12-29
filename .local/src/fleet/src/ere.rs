//! POSIX extended regular expressions through libc's own `regcomp` and `regexec`, the engine
//! bash's `[[ s =~ re ]]` runs, in the locale the environment names (bash calls `setlocale` too),
//! so a pattern a config file holds (the triage route table, a watch's `fault:`) matches in Rust
//! exactly as it matched in bash, with no dependency. A pattern regcomp refuses matches nothing,
//! as bash's `=~` returns 2 for it. `collate` is the same locale's order, the one bash sorts a glob
//! by and `sort` sorts lines by.

use std::cmp::Ordering;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::Once;

// regoff_t is an int in glibc and an off_t or long elsewhere (macOS, musl).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
type RegOff = i32;
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
type RegOff = i64;

#[repr(C)]
#[derive(Clone, Copy)]
struct RegMatch {
    so: RegOff,
    eo: RegOff,
}

/// regex_t, opaque: larger than any libc's (glibc 64 bytes, macOS 32), aligned for its pointers.
#[repr(C, align(8))]
struct RegexT([u8; 256]);

const REG_EXTENDED: c_int = 1; // mechanism: the same on glibc, musl and macOS
const REG_ICASE: c_int = 2; // mechanism: the same on glibc, musl and macOS
const REG_NOTBOL: c_int = 1; // mechanism: the same on glibc, musl and macOS
#[cfg(target_os = "macos")]
const REG_NEWLINE: c_int = 8; // mechanism: <regex.h>
#[cfg(not(target_os = "macos"))]
const REG_NEWLINE: c_int = 4; // mechanism: <regex.h>, glibc and musl
#[cfg(target_os = "macos")]
const LC_ALL: c_int = 0; // mechanism: <locale.h>
#[cfg(not(target_os = "macos"))]
const LC_ALL: c_int = 6; // mechanism: <locale.h>
const GROUPS: usize = 10; // mechanism: \0 to \9, more than any caller reads

extern "C" {
    fn regcomp(re: *mut RegexT, pat: *const c_char, flags: c_int) -> c_int;
    fn regexec(
        re: *const RegexT,
        s: *const c_char,
        n: usize,
        m: *mut RegMatch,
        flags: c_int,
    ) -> c_int;
    fn regfree(re: *mut RegexT);
    fn setlocale(cat: c_int, locale: *const c_char) -> *mut c_char;
    fn strcoll(a: *const c_char, b: *const c_char) -> c_int;
    fn fnmatch(pat: *const c_char, s: *const c_char, flags: c_int) -> c_int;
}

static LOCALE: Once = Once::new();

/// The environment's locale, read once, before any regcomp or strcoll of this process.
fn locale() {
    // SAFETY: setlocale with "" reads LC_ALL, LC_* and LANG; called once, before any reader.
    LOCALE.call_once(|| unsafe {
        setlocale(LC_ALL, c"".as_ptr());
    });
}

pub use agent_core::digits;

/// `text` with the characters an extended regex reads as syntax escaped.
pub fn re_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "[]\\.*^$+?(){}|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A `\w` character, one a `\b` stands beside: a letter, digit or underscore.
pub fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `grep -wF <w>` (`\bw\b`): `w` in `text` with no word character on either side; never an empty `w`.
pub fn has_word(text: &str, w: &str) -> bool {
    !w.is_empty()
        && text.match_indices(w).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + w.len()..].chars().next();
            !before.is_some_and(word_char) && !after.is_some_and(word_char)
        })
}

/// `a` against `b` in the locale's collation, ties (and a string holding a NUL) broken by bytes, as
/// GNU sort orders lines; under C or POSIX this is byte order.
pub fn collate(a: &str, b: &str) -> Ordering {
    locale();
    let by_locale = match (CString::new(a), CString::new(b)) {
        // SAFETY: two NUL-terminated strings.
        (Ok(x), Ok(y)) => unsafe { strcoll(x.as_ptr(), y.as_ptr()) }.cmp(&0),
        _ => Ordering::Equal,
    };
    by_locale.then_with(|| a.as_bytes().cmp(b.as_bytes()))
}

/// `[[ s == pat ]]` with `pat` unquoted: a shell glob (`*`, `?`, `[...]`, a `*` crossing `/`)
/// through libc's `fnmatch` in the environment's locale; false for a string holding a NUL.
pub fn glob(pat: &str, s: &str) -> bool {
    locale();
    match (CString::new(pat), CString::new(s)) {
        // SAFETY: two NUL-terminated strings; flags 0 is plain matching.
        (Ok(p), Ok(t)) => unsafe { fnmatch(p.as_ptr(), t.as_ptr(), 0) == 0 },
        _ => false,
    }
}

/// One compiled ERE; `None` inside when regcomp refused it.
pub struct Ere(Option<Box<RegexT>>);

impl Ere {
    pub fn new(pat: &str) -> Ere {
        Ere::compile(pat, REG_EXTENDED)
    }

    /// Case folded, as `grep -iE` matches.
    pub fn icase(pat: &str) -> Ere {
        Ere::compile(pat, REG_EXTENDED | REG_ICASE)
    }

    /// A pattern held as bytes (a picker's alternation of path names).
    pub fn bytes(pat: &[u8]) -> Ere {
        Ere::compile(pat, REG_EXTENDED)
    }

    fn compile(pat: impl Into<Vec<u8>>, flags: c_int) -> Ere {
        locale();
        let Ok(c) = CString::new(pat) else {
            return Ere(None);
        };
        let mut re = Box::new(RegexT([0; 256]));
        // SAFETY: re is a buffer larger than regex_t on every libc; regcomp fills it.
        let rc = unsafe { regcomp(&mut *re, c.as_ptr(), flags) };
        Ere((rc == 0).then_some(re))
    }

    /// The byte span of each group (group 0 the whole match, `None` for one that took no part) of
    /// the first match in `text` from byte `from` on; past the start `^` does not match
    /// (REG_NOTBOL), and `\b` reads `from` as a line start, so a pattern that opens on a word
    /// boundary must not be resumed mid-word. One `text` serves every call of a `s///g`, so a line
    /// with many matches is not copied once a match.
    fn find_at(&self, text: &CStr, from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let re = self.0.as_ref()?;
        let mut m = [RegMatch { so: -1, eo: -1 }; GROUPS];
        let flags = if from > 0 { REG_NOTBOL } else { 0 };
        // SAFETY: re was compiled by regcomp; m holds GROUPS entries; from is at most the text's
        // length, so the pointer stays inside the NUL-terminated buffer.
        let rc = unsafe {
            regexec(
                &**re,
                text.as_ptr().add(from),
                GROUPS,
                m.as_mut_ptr(),
                flags,
            )
        };
        (rc == 0 && m[0].so >= 0).then(|| {
            m.iter()
                .map(|g| (g.so >= 0).then(|| (from + g.so as usize, from + g.eo as usize)))
                .collect()
        })
    }

    /// sed's `s/<re>/<with>/` (`all`: `s///g`), `with` taken literally: each match, leftmost
    /// longest, left to right, the search going on after it; an empty match moves on one byte. Over
    /// bytes, since under the C locale a match may end inside a character. A text with a NUL is
    /// left as it is.
    pub fn replace(&self, text: &str, with: &str, all: bool) -> String {
        self.sed(text, all, |out, _, _| {
            out.extend_from_slice(with.as_bytes())
        })
    }

    /// [`Ere::replace`] with `\1` to `\9` in `with` standing for the groups, as sed reads them.
    pub fn substitute(&self, text: &str, with: &str, all: bool) -> String {
        self.sed(text, all, |out, t, g| {
            groups_into(out, t, g, with.as_bytes())
        })
    }

    /// Each match's text, leftmost longest, left to right, as `grep -oE` prints a line's.
    pub fn each(&self, text: &str) -> Vec<String> {
        let hits = std::cell::RefCell::new(Vec::new());
        self.sed(text, true, |_, t, g| {
            if let Some((a, b)) = g[0].filter(|(a, b)| a < b) {
                hits.borrow_mut()
                    .push(String::from_utf8_lossy(&t[a..b]).into_owned());
            }
        });
        hits.into_inner()
    }

    /// The match loop of [`Ere::replace`], `emit` writing each match's replacement from the text's
    /// bytes and the match's groups.
    fn sed(
        &self,
        text: &str,
        all: bool,
        emit: impl Fn(&mut Vec<u8>, &[u8], &[Option<(usize, usize)>]),
    ) -> String {
        if text.contains('\0') {
            return text.to_string();
        }
        String::from_utf8(self.sed_bytes(text.as_bytes(), all, emit))
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    /// The byte span of each group of the first match (group 0 the whole match), `None` for a
    /// group that took no part; `None` for no match.
    pub fn captures(&self, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
        let re = self.0.as_ref()?;
        let c = CString::new(text).ok()?;
        let mut m = [RegMatch { so: -1, eo: -1 }; GROUPS];
        // SAFETY: re was compiled by regcomp; m holds GROUPS entries.
        let rc = unsafe { regexec(&**re, c.as_ptr(), GROUPS, m.as_mut_ptr(), 0) };
        (rc == 0).then(|| {
            m.iter()
                .map(|g| (g.so >= 0).then_some((g.so as usize, g.eo as usize)))
                .collect()
        })
    }

    /// The span of the first match in `s` from byte `from` on, as [`Ere::find_at`] reads it.
    pub fn find(&self, s: &Subject, from: usize) -> Option<(usize, usize)> {
        self.find_at(&s.0, from.min(s.bytes().len()))?[0]
    }

    /// [`Ere::find`] with every group's span.
    pub fn find_groups(&self, s: &Subject, from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        self.find_at(&s.0, from.min(s.bytes().len()))
    }

    /// [`Ere::is_match`] over bytes, NULs dropped ([`Subject`]).
    pub fn hit(&self, text: &[u8]) -> bool {
        self.find(&Subject::new(text), 0).is_some()
    }

    /// [`Ere::replace`] over bytes, NULs dropped ([`Subject`]).
    pub fn replace_bytes(&self, text: &[u8], with: &[u8], all: bool) -> Vec<u8> {
        self.sed_bytes(text, all, |out, _, _| out.extend_from_slice(with))
    }

    /// [`Ere::substitute`] over bytes, NULs dropped ([`Subject`]).
    pub fn substitute_bytes(&self, text: &[u8], with: &[u8], all: bool) -> Vec<u8> {
        self.sed_bytes(text, all, |out, t, g| groups_into(out, t, g, with))
    }

    /// The match loop of [`Ere::replace_bytes`], `emit` writing each match's replacement from the
    /// text's bytes and the match's groups.
    fn sed_bytes(
        &self,
        text: &[u8],
        all: bool,
        emit: impl Fn(&mut Vec<u8>, &[u8], &[Option<(usize, usize)>]),
    ) -> Vec<u8> {
        let s = Subject::new(text);
        let t = s.bytes();
        let mut out = Vec::with_capacity(t.len());
        let mut at = 0;
        while at <= t.len() {
            let Some(g) = self.find_groups(&s, at) else {
                break;
            };
            let Some((a, b)) = g[0] else { break };
            out.extend_from_slice(&t[at..a]);
            emit(&mut out, t, &g);
            at = b;
            if a == b {
                out.extend_from_slice(t.get(b..=b).unwrap_or_default());
                at += 1;
            }
            if !all {
                break;
            }
        }
        out.extend_from_slice(t.get(at..).unwrap_or_default());
        out
    }

    /// The pattern compiled: `is_match` reads a refused one as matching nothing.
    pub fn ok(&self) -> bool {
        self.0.is_some()
    }

    pub fn is_match(&self, text: &str) -> bool {
        let (Some(re), Ok(c)) = (self.0.as_ref(), CString::new(text)) else {
            return false;
        };
        // SAFETY: re was compiled by regcomp; with no groups asked for, regexec writes no match.
        unsafe { regexec(&**re, c.as_ptr(), 0, std::ptr::null_mut(), 0) == 0 }
    }

    /// Group `i` of the first match as bash's `${BASH_REMATCH[i]}` holds it: empty for no match
    /// or a group that took no part.
    pub fn group(&self, text: &str, i: usize) -> String {
        self.captures(text)
            .and_then(|g| g.get(i).copied().flatten())
            .and_then(|(a, b)| text.get(a..b))
            .unwrap_or_default()
            .to_string()
    }
}

/// `with` for one match, `\1` to `\9` standing for its groups (`g`, spans in `t`), as sed reads them.
fn groups_into(out: &mut Vec<u8>, t: &[u8], g: &[Option<(usize, usize)>], with: &[u8]) {
    let mut i = 0;
    while i < with.len() {
        match with
            .get(i + 1)
            .filter(|d| with[i] == b'\\' && d.is_ascii_digit())
        {
            Some(d) => {
                if let Some(Some((x, y))) = g.get((d - b'0') as usize) {
                    out.extend_from_slice(&t[*x..*y]);
                }
                i += 2;
            }
            None => {
                out.push(with[i]);
                i += 1;
            }
        }
    }
}

/// A text as regexec reads it, with its NUL bytes dropped, as bash drops them from `$(cat)`.
pub struct Subject(CString);

impl Subject {
    pub fn new(text: &[u8]) -> Subject {
        let v: Vec<u8> = text.iter().copied().filter(|c| *c != 0).collect();
        Subject(CString::new(v).expect("no NUL is left"))
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// `grep -E <pat>` over the lines of a text, a text being its lines as a here-string hands them to
/// grep (`<<<"$x"`: `x` split at each newline). A refused pattern matches no line, as grep's
/// status 2 reads in an `&&`. The whole text is searched once, with `^`, `$` and a negated list
/// stopping at a newline (REG_NEWLINE): no match there is no line's, and a match that spans no
/// newline is one line's; only a match across lines (`[[:space:]]` matches a newline) is checked
/// line by line.
pub struct Grep {
    line: Ere,
    text: Ere,
}

impl Grep {
    pub fn new(pat: &[u8]) -> Grep {
        Grep {
            line: Ere::compile(pat, REG_EXTENDED),
            text: Ere::compile(pat, REG_EXTENDED | REG_NEWLINE),
        }
    }

    /// `grep -qE`: some line matches.
    pub fn any(&self, text: &[u8]) -> bool {
        let s = Subject::new(text);
        match self.text.find(&s, 0) {
            None => false,
            Some((a, b)) if !s.bytes()[a..b].contains(&b'\n') => true,
            Some(_) => s.bytes().split(|c| *c == b'\n').any(|l| self.matches(l)),
        }
    }

    /// One line matches.
    pub fn matches(&self, line: &[u8]) -> bool {
        self.line.hit(line)
    }

    /// `grep -vE`: the lines that do not match, one a line, none trailing.
    pub fn without(&self, text: &[u8]) -> Vec<u8> {
        let kept: Vec<&[u8]> = text
            .split(|c| *c == b'\n')
            .filter(|l| !self.matches(l))
            .collect();
        kept.join(&b'\n')
    }

    /// `grep -oE`: each line's matches, leftmost longest, left to right, an empty one skipped.
    pub fn each(&self, text: &[u8]) -> Vec<Vec<u8>> {
        let mut out = vec![];
        if !self.any(text) {
            return out;
        }
        for l in text.split(|c| *c == b'\n') {
            let s = Subject::new(l);
            let mut at = 0;
            while at <= s.bytes().len() {
                let Some((a, b)) = self.line.find(&s, at) else {
                    break;
                };
                if a < b {
                    out.push(s.bytes()[a..b].to_vec());
                    at = b;
                } else {
                    at = b + 1;
                }
            }
        }
        out
    }
}

impl Drop for Ere {
    fn drop(&mut self) {
        if let Some(re) = self.0.as_mut() {
            // SAFETY: compiled by regcomp and freed once.
            unsafe { regfree(&mut **re) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_regex_metacharacter_is_escaped_and_a_word_is_not() {
        assert_eq!(re_quote("o/r.git"), "o/r\\.git");
        assert_eq!(
            re_quote("a[b]c\\d*e^f$g+h?i(j)k{l}m|n"),
            "a\\[b\\]c\\\\d\\*e\\^f\\$g\\+h\\?i\\(j\\)k\\{l\\}m\\|n"
        );
        assert_eq!(re_quote("feature-x_1"), "feature-x_1");
    }

    #[test]
    fn has_word_reads_as_grep_w() {
        assert!(has_word("a lv-9 b", "lv-9"));
        assert!(!has_word("lv-90", "lv-9"));
        assert!(has_word("x lv-90 lv-9", "lv-9"));
        assert!(!has_word("", "lv-9"));
        assert!(!has_word("lv-9", ""));
    }

    #[test]
    fn glob_matches_as_bash_double_bracket_does() {
        assert!(glob("game-*-v*", "game-web-v1.2.3"));
        assert!(glob("v[0-9]*", "v1.0"));
        assert!(
            glob("a*", "a/b"),
            "a star crosses a slash, as [[ == ]] does"
        );
        assert!(glob("v?.0", "v1.0"));
        // NEGATIVE CONTROL: a near miss and a NUL never match
        assert!(!glob("game-*-v*", "game-v1.2.3"));
        assert!(!glob("v[0-9]*", "vx"));
        assert!(!glob("a*", "a\0b"));
    }

    #[test]
    fn groups_read_as_bash_rematch_does() {
        let re = Ere::new(r"^check\(watch\): ([a-z-]+) tripped( since)?");
        assert!(re.is_match("check(watch): spend tripped"));
        assert_eq!(re.group("check(watch): spend tripped", 1), "spend");
        assert_eq!(
            re.group("check(watch): spend tripped", 2),
            "",
            "a group that took no part"
        );
        assert_eq!(re.group("nothing", 1), "");
        let alt = Ere::new("(^|[^a-z0-9_-])standing([^a-z0-9_-]|$)");
        assert!(alt.is_match("^x: (outstanding|standing) t"));
        assert!(!alt.is_match("^x: (outstanding|standing-by) t"));
    }

    #[test]
    fn collate_is_a_total_order_with_bytes_breaking_ties() {
        assert_eq!(collate("a", "b"), Ordering::Less);
        assert_eq!(collate("b", "a"), Ordering::Greater);
        assert_eq!(collate("same", "same"), Ordering::Equal);
        assert_eq!(
            collate("a\0b", "a\0c"),
            Ordering::Less,
            "a NUL compares by bytes"
        );
    }

    #[test]
    fn substitute_reads_group_references_and_keeps_the_rest() {
        let re = Ere::new("(a+)(b)");
        assert_eq!(re.substitute("xaabyab", r"\2\1", false), "xbaayab");
        assert_eq!(re.substitute("xaabyab", r"\2\1", true), "xbaayba");
        assert_eq!(re.substitute("none", r"\1", true), "none");
        let start = Ere::new("^(x)");
        assert_eq!(start.substitute("xxx", r"[\1]", true), "[x]xx");
    }

    #[test]
    fn replace_runs_as_sed_s_does() {
        let n = Ere::new("[0-9]+");
        assert_eq!(n.replace("a1 b22 c", "N", true), "aN bN c");
        assert_eq!(n.replace("a1 b22 c", "N", false), "aN b22 c");
        assert_eq!(n.replace("none", "N", true), "none");
        let start = Ere::new("^x");
        assert_eq!(
            start.replace("xxx", "y", true),
            "yxx",
            "^ matches only at the start"
        );
        let empty = Ere::new("z*");
        assert_eq!(empty.replace("ab", "-", true), "-a-b-");
        let hex = Ere::new(r"\b[0-9a-f]{7,}\b");
        assert_eq!(
            hex.replace("at deadbeef1 and cafebabe0x", "H", true),
            "at H and cafebabe0x"
        );
        assert!(Ere::icase("error").is_match("FATAL ERROR here"));
        assert!(!Ere::new("error").is_match("FATAL ERROR here"));
    }

    #[test]
    fn grep_reads_lines_as_grep_e_does() {
        let g = Grep::new(b"^b[[:space:]]*c$");
        assert!(!g.any(b"a b\nc"), "a match across lines is no line's");
        assert!(g.any(b"a\nb c\nd"));
        assert!(Grep::new(b"^$").any(b""), "an empty text is one empty line");
        let sp = Grep::new(b"x[[:space:]]+y");
        assert!(!sp.any(b"x\ny"));
        assert!(sp.any(b"x\ny\nx y"));
        assert_eq!(
            Grep::new(b"[a-z]+").each(b"ab 12 cd\n\nef"),
            vec![b"ab".to_vec(), b"cd".to_vec(), b"ef".to_vec()]
        );
        assert_eq!(Grep::new(b"^#").without(b"#a\nb\n#c\nd"), b"b\nd");
        assert!(!Grep::new(b"(bad").any(b"(bad"));
        assert!(
            Grep::new(b"a.c").any(b"a\0bc"),
            "a NUL is dropped, as $(cat) drops it"
        );
    }

    #[test]
    fn a_pattern_regcomp_refuses_matches_nothing() {
        let bad = Ere::new("(unclosed");
        assert!(!bad.is_match("(unclosed"));
        assert_eq!(bad.group("(unclosed", 0), "");
    }
}
