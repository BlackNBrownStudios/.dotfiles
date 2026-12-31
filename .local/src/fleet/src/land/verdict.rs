//! Whether a second agent's fail on a landing's PR still holds, against the head and the body in front of the validate
//! gate.
//!
//! Why: a fail on the body alone (`--body-only`) has no code to fix, and a clean merge-up keeps a fail, so it could only
//! be cleared by filing a validate item by hand (ar-10980, #6647). An edited body never passes by itself: a new validate
//! item reviews it.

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
}

/// Whether the fail DESC holds on a head that adds to the failed commit only merges that leave its diff as it was (`ancestry::adds_only_merges`,
/// which the validate gate's covers reads first). BODY counts only for a marked DESC.
pub(super) fn hold(desc: &str, body: &str) -> Hold {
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
}
