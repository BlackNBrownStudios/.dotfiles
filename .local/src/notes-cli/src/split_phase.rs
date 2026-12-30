//! A session that splits a phase of its plan into sub-phases files them as queue items, never as
//! board or Inbox rows (ar-12455). ar-11697 wrote P13a to P13e as Inbox lines while inbox-triage
//! was held, so nothing started them: `agent-queue add --plan` files each phase as an item gated
//! on the one before, and a row that leads with a sub-phase label is that phase's line.

/// The sub-phase label (`P13a`) a row's text opens with, as plans.rs `sub_label` reads one.
fn sub_phase_head(text: &str) -> Option<&str> {
    let word = text.split_whitespace().next()?;
    let word = word.trim_end_matches([':', '.', ',', ')']);
    let digits = word.strip_prefix(['P', 'p'])?;
    let letter = digits.chars().last()?;
    let n = &digits[..digits.len() - letter.len_utf8()];
    let ok = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && letter.is_ascii_lowercase();
    ok.then_some(word)
}

/// Why `text`, filed by a queue session (`in_session`), is refused: it leads with a sub-phase label.
fn refusal(text: &str, in_session: bool) -> Option<String> {
    let head = sub_phase_head(text).filter(|_| in_session)?;
    Some(format!(
        "'{head}' is a sub-phase of a plan, and a row filed here would wait on a board nothing may be reading; \
         write it as a `- [ ] {head} (after <N>; needs <result>)` line in the plan's Phases and file it with \
         `agent-queue add --plan <plan>`, which queues each phase as an item; nothing was written"
    ))
}

/// What a new row's text must pass before a writer routes it: a readable `#at/` gate
/// ([`crate::at_gate::refuse_unread`]), and no sub-phase of a plan ([`refuse_sub_phase`]).
pub(crate) fn refuse_row_text(text: &str) -> anyhow::Result<()> {
    crate::at_gate::refuse_unread("", text)?;
    refuse_sub_phase(text)
}

/// Refuse a row that is a plan sub-phase when `$AGENT_QUEUE_ITEM` says a queue session files it.
fn refuse_sub_phase(text: &str) -> anyhow::Result<()> {
    let in_session = std::env::var("AGENT_QUEUE_ITEM").is_ok_and(|v| !v.is_empty());
    match refusal(text, in_session) {
        Some(why) => anyhow::bail!("{why}"),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::refusal;

    #[test]
    fn a_session_row_led_by_a_sub_phase_label_is_refused() {
        for t in [
            "P13a (independent) pr-ci.sh in Rust #size/s",
            "p13b pr-ci",
            "P3c (after 3; needs x)",
            "P13a: pr-ci.sh in Rust",
        ] {
            let why = refusal(t, true).unwrap_or_default();
            assert!(why.contains("agent-queue add --plan"), "{t}");
        }
    }

    #[test]
    fn a_whole_phase_a_title_or_a_human_row_is_not() {
        for t in [
            "P13 pr-ci.sh in Rust",
            "fix(dispatch): P13a mentioned later",
            "Plan the next step",
            "P13ab word",
            "P a",
            "",
        ] {
            assert!(refusal(t, true).is_none(), "{t}");
        }
        assert!(refusal("P13a pr-ci", false).is_none());
    }
}
