//! Shell idioms the ported bash read by, one copy for every tool: `$(cat f)`, a fixed-string search
//! in bytes, and the `none` an empty list prints. A leaf module, so a tool that uses one pulls no
//! other tool's module into its build closure (tests/pick.sh).

use std::path::Path;

/// `$(cat <path>)`: the file's text less its trailing newlines; `None` when it cannot be read.
pub fn cat(path: impl AsRef<Path>) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    Some(
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// Where `needle` first starts in `hay`, as `str::find` reads it: an empty needle at 0.
pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A list's text, or `none` when it is empty.
pub fn or_none(s: &str) -> &str {
    if s.is_empty() {
        "none"
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_and_or_none_read_as_the_shell_did() {
        assert_eq!(find(b"a run=1", b" run="), Some(1));
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"ab", b""), Some(0));
        assert_eq!(or_none(""), "none");
        assert_eq!(or_none("a, b"), "a, b");
        assert_eq!(cat("/nonexistent/fleet-text"), None);
    }
}
