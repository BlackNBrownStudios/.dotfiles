//! What a cancelled ask carries over when reconcile poses it again.

use super::field;

/// Whether approval `ask` was the human's own: its poster said so, or the judge left it to them (an ask from
/// before `human_yes` carries no flag). Posed again it stays theirs, as it does on a later judge pass.
pub(super) fn was_humans(ask: &str) -> bool {
    field(ask, "human_yes") == "yes" || field(ask, "judge") == "human"
}

/// The ask's options as post takes them, slug=meaning pipe-joined: `options:` holds the slugs and `option_notes:`
/// their meanings, pipe-aligned, and post refuses a bare slug, so a missing meaning reads as agent-ask's audit words.
pub(super) fn post_options(ask: &str) -> String {
    let options = field(ask, "options");
    if options.is_empty() {
        return String::new();
    }
    let notes: Vec<&str> = field(ask, "option_notes").split('|').collect();
    let note = |i: usize| {
        notes
            .get(i)
            .filter(|n| !n.is_empty())
            .copied()
            .unwrap_or("as the asker offered it")
    };
    let opts: Vec<String> = options
        .split('|')
        .enumerate()
        .map(|(i, o)| format!("{o}={}", note(i)))
        .collect();
    opts.join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_left_to_the_human_is_posed_again_as_theirs() {
        assert!(was_humans("kind: approval\nhuman_yes: yes\n"));
        assert!(was_humans("kind: approval\njudge: human\n"));
        assert!(!was_humans("kind: approval\njudge: take-recommend\n"));
        assert!(!was_humans("kind: approval\n"));
    }
}
