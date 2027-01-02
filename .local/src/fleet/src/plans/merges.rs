//! The PRs a plan says its approval is the merge yes for, and the ledger that approval is recorded in.

use super::{fence, records};

/// The approved-plan ledger.
pub fn ledger() -> std::path::PathBuf {
    crate::env_set("PLAN_LEDGER").map_or_else(
        || agent_core::store::path("plans").join("approved.jsonl"),
        std::path::PathBuf::from,
    )
}

/// What a plan's `merges:` lines say (planning.md, Merges:).
#[derive(Debug, Default, PartialEq)]
pub struct Merges {
    /// Each PR they name, `<owner>/<repo>#<N>`, once.
    pub prs: Vec<String>,
    /// Their words that are no such PR.
    pub odd: Vec<String>,
}

/// The `merges:` lines of a plan outside code fences, None when it has none. `none` names no PR.
pub fn merges(text: &str) -> Option<Merges> {
    let (mut f, mut out) = (false, None);
    for l in records(text) {
        if fence(l) {
            f = !f;
        } else if let Some(r) = l.strip_prefix("merges:").filter(|_| !f) {
            let m: &mut Merges = out.get_or_insert_default();
            for w in r.split([' ', '\t', ',', '`']).filter(|w| !w.is_empty()) {
                let to = if agent_core::md::is_pr_ref(w) {
                    &mut m.prs
                } else {
                    &mut m.odd
                };
                if w != "none" && !to.iter().any(|h| h == w) {
                    to.push(w.to_string());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merges_line_gives_each_pr_once_and_the_words_that_are_none() {
        let t = "```\nmerges: o/r#1\n```\nmerges: o/r#7, `k/.i#8` o/r#7\n  merges: o/r#2\nmerges: none\nmerges: r#9 #3 o/r#4x\n";
        let m = merges(t).unwrap();
        assert_eq!(m.prs, ["o/r#7", "k/.i#8"]);
        assert_eq!(m.odd, ["r#9", "#3", "o/r#4x"]);
        assert_eq!(merges("merges: none\n"), Some(Merges::default()));
        assert_eq!(merges("it merges: o/r#7\n"), None);
    }
}
