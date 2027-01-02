//! Which ask the gate of a cancelled ask follows (reconcile.rs `cancelled`), and whether it may be posed again (`repose`).

use super::reconcile::REPOSED_MARK;
use crate::ask::consent::asks_for_one;
use agent_core::asks::Ask;
use fleet_base::ere::Ere;

/// The ask a cancelled ask's gate follows and how to say it, from its closed_reason: the older ask join_ask moved
/// it to, the answer expire cancelled it as a duplicate of (ar-4703), or for an ask for one protected change cancelled
/// as superseded (its PR moved) the ask for the content the PR has now (`successor`, agent-ask successor, ar-12346).
/// Any other cancel, a human's or a moot one included, follows none: an empty target.
pub(super) fn follows(rsn: &str, successor: impl FnOnce() -> String) -> (String, String) {
    let joined = Ere::new("^(joined|duplicate of) ([A-Za-z0-9_-]+):");
    if joined.is_match(rsn) {
        let how = joined.group(rsn, 1);
        let how = if how == "joined" {
            how
        } else {
            "was cancelled as a duplicate of".to_string()
        };
        (how, joined.group(rsn, 2))
    } else if rsn.starts_with("superseded:") {
        ("was superseded by".to_string(), successor())
    } else {
        (String::new(), String::new())
    }
}

/// Whether a cancelled ask, by the text `agent-ask show` gave, may be posed again: not a copy posed once already, nor
/// an ask for one protected change. A copy of that holds content its PR may no longer have, and agent-land takes a yes
/// only to the ask as it posted it (ask/consent.rs), so it could approve nothing (ar-12346). Read from the text in
/// hand, so no failed call can read as leave to post.
pub(super) fn may_repose(ask: &str) -> bool {
    let ask = Ask::parse(ask);
    !ask.get("context").starts_with(REPOSED_MARK) && !asks_for_one(&ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_superseded_protected_ask_follows_its_successor_and_no_other_cancel_does() {
        let none = || -> String { panic!("only a superseded ask reads its successor") };
        assert_eq!(
            follows("superseded: the PR changed", || "pc2".into()),
            ("was superseded by".into(), "pc2".into())
        );
        // No newer ask yet: nothing to follow, so the row goes to the sheet.
        assert_eq!(
            follows("superseded: the PR changed", String::new),
            ("was superseded by".into(), String::new())
        );
        assert_eq!(
            follows("joined hold1: the same question", none),
            ("joined".into(), "hold1".into())
        );
        assert_eq!(
            follows("duplicate of hold1: the human answered", none),
            ("was cancelled as a duplicate of".into(), "hold1".into())
        );
        // NEGATIVE CONTROL: a moot or a human's cancel of an ask for one protected change follows no newer ask.
        for rsn in [
            "moot: the PR changes no protected file now",
            "the human: skip it",
            "stale",
        ] {
            assert_eq!(follows(rsn, none), (String::new(), String::new()), "{rsn}");
        }
    }

    #[test]
    fn an_ask_for_one_protected_change_or_a_copy_is_never_posed_again() {
        let may = |kind: &str, ctx: &str| {
            may_repose(&format!(
                "id: A\nstatus: cancelled\nkind: {kind}\ncontext: {ctx}\n"
            ))
        };
        assert!(!may(
            "approval",
            "Its lines: +a. (change aaaaaaaaaaaa of o/r#8)"
        ));
        assert!(!may(
            "question",
            &format!("{REPOSED_MARK} ask Z was cancelled.")
        ));
        // NEGATIVE CONTROL: any other cancelled ask is posed again.
        assert!(may("approval", "Retry the row?"));
        assert!(may("question", "pick a colour"));
    }
}
