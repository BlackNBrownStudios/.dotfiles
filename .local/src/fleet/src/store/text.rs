//! Text stored in item and ask fields.

/// A value on one line: tabs and line breaks become spaces, runs of spaces one, and no space at
/// either end (fmt.sh `oneline`).
pub(crate) fn oneline(s: &str) -> String {
    s.replace(['\n', '\t'], " ")
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `s` cut to `n` characters.
pub fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oneline_joins_lines_and_squeezes_spaces() {
        assert_eq!(oneline("  a\tb\n\nc  "), "a b c");
    }
}
