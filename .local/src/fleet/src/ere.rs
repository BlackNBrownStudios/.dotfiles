//! POSIX extended regular expressions through libc's own `regcomp` and `regexec`, the engine
//! bash's `[[ s =~ re ]]` runs, in the locale the environment names (bash calls `setlocale` too),
//! so a pattern a config file holds (the triage route table, a watch's `fault:`) matches in Rust
//! exactly as it matched in bash, with no dependency. A pattern regcomp refuses matches nothing,
//! as bash's `=~` returns 2 for it. `collate` is the same locale's order, the one bash sorts a glob
//! by and `sort` sorts lines by.

use std::cmp::Ordering;
use std::ffi::CString;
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
}

static LOCALE: Once = Once::new();

/// The environment's locale, read once, before any regcomp or strcoll of this process.
fn locale() {
    // SAFETY: setlocale with "" reads LC_ALL, LC_* and LANG; called once, before any reader.
    LOCALE.call_once(|| unsafe {
        setlocale(LC_ALL, c"".as_ptr());
    });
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

/// One compiled ERE; `None` inside when regcomp refused it.
pub struct Ere(Option<Box<RegexT>>);

impl Ere {
    pub fn new(pat: &str) -> Ere {
        locale();
        let Ok(c) = CString::new(pat) else {
            return Ere(None);
        };
        let mut re = Box::new(RegexT([0; 256]));
        // SAFETY: re is a buffer larger than regex_t on every libc; regcomp fills it.
        let rc = unsafe { regcomp(&mut *re, c.as_ptr(), REG_EXTENDED) };
        Ere((rc == 0).then_some(re))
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
    fn a_pattern_regcomp_refuses_matches_nothing() {
        let bad = Ere::new("(unclosed");
        assert!(!bad.is_match("(unclosed"));
        assert_eq!(bad.group("(unclosed", 0), "");
    }
}
