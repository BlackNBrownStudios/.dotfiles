//! The keyed outbox dedupe: a keyed automated row is proposed once while its outbox line is
//! open, and not again within a week of triage dropping it.

use super::*;

/// How long a key triage dropped stays proposed: triage dropped it, so a filer that re-proposes
/// its key every pass would burn a judgement each time.
pub(super) const DROPPED_DAYS: i64 = 7;

/// Whether `text` holds `key` as whole words: `check(watch): x` is not `check(watch): x-extra`,
/// but is `check(watch): x: cause` (punctuation ends the key as a space does).
pub(super) fn names_key(text: &str, key: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(key).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + key.len()..].chars().next();
        before.is_none_or(char::is_whitespace) && after.is_none_or(|c| !word(c))
    })
}

/// Whether the row keyed `key` for project `name` is already proposed: an open outbox line for
/// `name` carries the key, or triage dropped one within [`DROPPED_DAYS`] (a `dropped` event from
/// the outbox or `name` whose text holds it, but not a page edit's), or a sweep left it waiting
/// in the project's Inbox (a `moved` event with [`INBOXED_WHY`]). An unkeyed line needs no lookup: `outbox::append`
/// writes an identical line once.
pub(super) fn proposed_earlier(p: &Profile, name: &str, key: &str) -> Result<bool> {
    let tag = format!("#p:{name}");
    let open = crate::outbox::lines(p)?
        .iter()
        .any(|l| l.text.split_whitespace().any(|w| w == tag) && names_key(&l.text, key));
    if open {
        return Ok(true);
    }
    let cut = chrono::Local::now() - chrono::Duration::days(DROPPED_DAYS);
    use crate::outbox::{INBOXED_WHY, PUT_WHY};
    Ok(
        crate::ingest::matching(p, |l| l.contains("dropped") || l.contains("moved"))
            .iter()
            .any(|e| {
                let turned_away = match e.action.as_str() {
                    "dropped" => {
                        (e.from == name || e.from == "outbox") && e.why.as_deref() != Some(PUT_WHY)
                    }
                    "moved" => e.from == "outbox" && e.why.as_deref() == Some(INBOXED_WHY),
                    _ => false,
                };
                turned_away
                    && names_key(&e.text, key)
                    && chrono::DateTime::parse_from_rfc3339(&e.ts).is_ok_and(|t| t >= cut)
            }),
    )
}
