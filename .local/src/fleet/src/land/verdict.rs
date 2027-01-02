//! Whether a second agent's fail on a landing's PR still holds, against the head and the body in front of the validate
//! gate.
//!
//! Why: a fail on the body alone (`--body-only`) has no code to fix, and a clean merge-up keeps a fail, so it could only
//! be cleared by filing a validate item by hand (ar-10980, #6647). An edited body never passes by itself: a new validate
//! item reviews it. A fail a review of another PR posted (a commit two PRs share) judged that PR, so it holds only on
//! the exact commit it failed: a merge-up of this PR, a new head or this PR's own verdict ends it (ar-13018).

/// What opens a marked fail's note.
const MARK: &str = "[body ";

/// The mark of BODY, `[body HASH]`, which the verdict gate puts after `<vslug>: ` in the status of a fail the body alone
/// caused. A forge hands a body back with CRs and the shell trims its end, so neither counts as an edit.
pub(super) fn body_mark(body: &str) -> String {
    let same = body.replace('\r', "");
    let hash = fleet_base::sha1::hex(same.trim_end().as_bytes());
    format!("{MARK}{}]", &hash[..12])
}

/// DESC, a fail's status description, carries a mark, so the body counts.
pub(super) fn marked(desc: &str) -> bool {
    note(desc).starts_with(MARK)
}

fn note(desc: &str) -> &str {
    desc.split_once(": ").map_or("", |(_, note)| note)
}

/// What a fail says of the head and body now.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Hold {
    Holds,
    /// Marked, and the body is the one it judged.
    HoldsBody,
    /// Marked, and the body changed.
    Edited,
    /// Posted by a review of another PR, and the head is not the commit it failed.
    Moved,
}

/// Whose review posted a fail, against the PR in front of the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum By {
    /// This PR's own validate item.
    Ours,
    /// A review of another PR; EXACT when the head that would merge is the commit it failed.
    OtherPr { exact: bool },
}

/// Whether the fail DESC, by BY, holds. A fail of another PR's review holds only on its exact commit, where this PR's
/// own verdict, posted later, is the newest status and replaces it.
pub(super) fn hold_by(desc: &str, body: &str, by: By) -> Hold {
    match by {
        By::OtherPr { exact: false } => Hold::Moved,
        _ => hold(desc, body),
    }
}

/// Whether the fail DESC holds on a head that adds to the failed commit only merges that leave its diff as it was (`ancestry::adds_only_merges`,
/// which the validate gate's covers reads first). BODY counts only for a marked DESC.
fn hold(desc: &str, body: &str) -> Hold {
    match note(desc) {
        n if !n.starts_with(MARK) => Hold::Holds,
        n if n.starts_with(&body_mark(body)) => Hold::HoldsBody,
        _ => Hold::Edited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_fail_holds_only_while_the_body_it_judged_stands() {
        let desc = format!("validate-a-01234567: {} reword it", body_mark("one\n"));
        assert_eq!(hold(&desc, "one\r\n\r\n"), Hold::HoldsBody);
        assert_eq!(hold(&desc, "two"), Hold::Edited);
    }

    #[test]
    fn an_unmarked_fail_holds_whatever_the_body_says() {
        let desc = "validate-a-01234567: the [body x] of this note is not at its start";
        assert_eq!(hold(desc, "two"), Hold::Holds);
    }

    #[test]
    fn a_wrong_pr_fail_holds_only_on_the_commit_it_failed() {
        let desc = "validate-b-89abcdef: reviewed the mirror's #5";
        let other = |exact| hold_by(desc, "", By::OtherPr { exact });
        assert_eq!(other(false), Hold::Moved);
        assert_eq!(other(true), Hold::Holds);
        // NEGATIVE CONTROL: this PR's own fail still carries across merge-only heads, which covers already read
        assert_eq!(hold_by(desc, "", By::Ours), Hold::Holds);
    }

    #[test]
    fn a_wrong_pr_fail_moves_on_even_when_marked() {
        let desc = format!("validate-b-89abcdef: {} reword it", body_mark("one"));
        assert_eq!(
            hold_by(&desc, "one", By::OtherPr { exact: false }),
            Hold::Moved
        );
        assert_eq!(
            hold_by(&desc, "one", By::OtherPr { exact: true }),
            Hold::HoldsBody
        );
        assert_eq!(hold_by(&desc, "one", By::Ours), Hold::HoldsBody);
    }

    #[test]
    fn a_mark_counts_only_at_the_start_of_the_note() {
        assert!(marked(&format!(
            "validate-a-01234567: {} x",
            body_mark("b")
        )));
        assert!(!marked("validate-a-01234567: the [body x] of this note"));
        assert!(!marked("[body x]"));
    }
}
