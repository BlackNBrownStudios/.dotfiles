//! The priority words, read from `.config/priority/priorities.json`, the one table the shell
//! (`.local/lib/priority.sh`) reads too (docs priority.md). A rank is the index of the word, so 0
//! is the most urgent. A caller that wants the other order flips the comparison, never the table.
//!
//! The scales that keep their own words are not this table: a watch severity, a runner's
//! `PRIORITY` and the gateway's must/low/off.

use serde::Deserialize;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../../../../.config/priority/priorities.json");

#[derive(Deserialize)]
struct Raw {
    words: Vec<String>,
    row_default: String,
}

struct Table {
    words: Vec<&'static str>,
    row_default: &'static str,
}

// Read once and kept for the process, so a word is a `&'static str` like the consts it replaces.
fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let raw: Raw = serde_json::from_str(TABLE).expect("priorities.json: words and row_default");
        assert!(
            raw.words.contains(&raw.row_default),
            "priorities.json: row_default is not a word"
        );
        let keep = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let row_default = keep(raw.row_default);
        Table {
            words: raw.words.into_iter().map(keep).collect(),
            row_default,
        }
    })
}

/// The words, most urgent first.
pub fn words() -> &'static [&'static str] {
    &table().words
}

/// The word an untagged row reads as.
pub fn row_default() -> &'static str {
    table().row_default
}

/// A word's rank, 0 the most urgent; None for any other word.
pub fn rank(word: &str) -> Option<usize> {
    words().iter().position(|w| *w == word)
}

/// Whether `word` is a priority word.
pub fn is_word(word: &str) -> bool {
    rank(word).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_four_words_most_urgent_first() {
        assert_eq!(words(), ["urgent", "high", "normal", "low"]);
        assert_eq!(row_default(), "normal");
        assert_eq!(rank("urgent"), Some(0));
        assert_eq!(rank("low"), Some(3));
        assert!(!is_word("medium") && !is_word(""));
    }
}
