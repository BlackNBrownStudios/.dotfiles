//! A runner pass's verdict words and their classes (owners.json `agent-verdicts`), their one home. Every
//! last-outcome on the fleet is one of these, plus agentctl's transient PENDING (seeded at start, STALLED
//! if the runner never reports); `agent-core proof` refuses a word outside them.
//!
//! - WORKED: the run changed what it was meant to change
//! - NOOP: nothing to do, and the run said so
//! - BLOCKED: it had work it could not do: it posted a pending ask, or a gate held runnable work
//!   (fleet-dispatch). A warning on every dashboard, never a page
//! - FAILED: the run errored: the harness or a step it needs exited non-zero
//! - STALLED: exit 0 but no work and no NOOP marker, or a plan instead of work

const AGENT_VERDICTS: [&str; 5] = ["WORKED", "NOOP", "BLOCKED", "FAILED", "STALLED"];
const AGENT_VERDICTS_BAD: [&str; 2] = ["FAILED", "STALLED"];
const AGENT_VERDICTS_WAIT: [&str; 1] = ["BLOCKED"];

/// A last-outcome a runner may report.
pub fn is_verdict(word: &str) -> bool {
    AGENT_VERDICTS.contains(&word)
}

/// The pass failed.
pub fn is_bad(word: &str) -> bool {
    AGENT_VERDICTS_BAD.contains(&word)
}

/// The pass waited on a gate and did no work.
pub fn is_wait(word: &str) -> bool {
    AGENT_VERDICTS_WAIT.contains(&word)
}

/// The words that say a pass did not finish its work: the bad ones, then the waiting ones.
pub fn flagged() -> impl Iterator<Item = &'static str> {
    AGENT_VERDICTS_BAD.into_iter().chain(AGENT_VERDICTS_WAIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_has_its_class() {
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
