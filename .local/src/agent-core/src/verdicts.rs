//! A runner pass's verdict words and their classes (fleet-states `agent-verdicts`), read from the
//! lines of agent-proof.sh that own them, which its jq readers parse too. The one Rust reader:
//! hub-core's `word_ok` and the fleet crate's verdict writer both ask here.

const AGENT_PROOF: &str = include_str!("../../../lib/agent-proof.sh");

/// The words of agent-proof.sh's `<name>='...'` line, empty when it has none.
fn line(name: &str) -> &'static str {
    let lead = format!("{name}='");
    AGENT_PROOF
        .lines()
        .find_map(|l| l.strip_prefix(lead.as_str()))
        .and_then(|l| l.split('\'').next())
        .unwrap_or("")
}

fn has(name: &str, word: &str) -> bool {
    line(name).split_whitespace().any(|w| w == word)
}

/// `AGENT_VERDICTS`: every last-outcome on the fleet is one of these (plus agentctl's transient
/// PENDING).
pub fn is_verdict(word: &str) -> bool {
    has("AGENT_VERDICTS", word)
}

/// `AGENT_VERDICTS_BAD`: the pass failed.
pub fn is_bad(word: &str) -> bool {
    has("AGENT_VERDICTS_BAD", word)
}

/// `AGENT_VERDICTS_WAIT`: the pass waited on a gate and did no work.
pub fn is_wait(word: &str) -> bool {
    has("AGENT_VERDICTS_WAIT", word)
}

/// The words that say a pass did not finish its work: the bad ones, then the waiting ones.
pub fn flagged() -> impl Iterator<Item = &'static str> {
    line("AGENT_VERDICTS_BAD")
        .split_whitespace()
        .chain(line("AGENT_VERDICTS_WAIT").split_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_and_classes_are_agent_proofs_lines() {
        for w in ["WORKED", "NOOP", "BLOCKED", "FAILED", "STALLED"] {
            assert!(is_verdict(w), "{w}");
        }
        for w in ["DONE", "PENDING", "worked", "", "WORKED NOOP"] {
            assert!(!is_verdict(w), "{w}");
        }
        assert!(is_bad("FAILED") && is_bad("STALLED") && !is_bad("BLOCKED") && !is_bad("WORKED"));
        assert!(is_wait("BLOCKED") && !is_wait("NOOP") && !is_wait("FAILED"));
        assert_eq!(
            flagged().collect::<Vec<_>>(),
            ["FAILED", "STALLED", "BLOCKED"]
        );
    }
}
