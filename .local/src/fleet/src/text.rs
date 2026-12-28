//! Shell idioms the ported bash read by, one copy for every tool: `$(cat f)` and the `none` an empty
//! list prints. The fixed-string search in bytes is agent-core's `pick::graph::find`. A leaf module, so a tool that uses one pulls no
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
    fn or_none_and_cat_read_as_the_shell_did() {
        assert_eq!(or_none(""), "none");
        assert_eq!(or_none("a, b"), "a, b");
        assert_eq!(cat("/nonexistent/fleet-text"), None);
    }
}
