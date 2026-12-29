//! Shell idioms the ported bash read by, one copy for every tool: `$(cat f)`, the `none` an empty
//! list prints and a lab page's stage tag. The fixed-string search in bytes is agent-core's
//! `pick::graph::find`. A leaf module, so a tool that uses one pulls no other tool's module into its
//! build closure (tests/pick.sh).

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

/// The first hashtag of `vocab` in the page's head, all above its first `## ` heading: a tag below
/// it is a fact about one task. One outside the vocabulary is ignored (lab-feed.sh `lab_head_tag`).
pub fn head_tag<'a>(page: &str, vocab: &[&'a str]) -> Option<&'a str> {
    page.lines()
        .take_while(|l| !l.starts_with("## "))
        .flat_map(str::split_whitespace)
        .filter_map(|w| w.strip_prefix('#'))
        .find_map(|w| {
            let tag: String = w
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(*c))
                .collect();
            vocab.iter().find(|v| **v == tag).copied()
        })
}

/// The string, or `-` for an empty one.
pub fn dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
    }
}

/// What follows the first `/`: a branch without its remote, a tmux target without its server.
pub fn after_slash(s: &str) -> &str {
    s.split_once('/').map_or(s, |(_, rest)| rest)
}

/// ` (note)` after a line's main text, nothing for an empty note.
pub fn paren(note: &str) -> String {
    if note.is_empty() {
        String::new()
    } else {
        format!(" ({note})")
    }
}

/// The records of `text` as awk reads them: split on `\n` alone, so a `\r` stays and a blank one is
/// kept; none of an empty text.
pub fn records(text: &str) -> impl Iterator<Item = &str> {
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .filter(move |_| !text.is_empty())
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
