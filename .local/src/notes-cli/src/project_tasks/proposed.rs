//! The keyed outbox dedupe: a keyed automated row is proposed once while its outbox line is
//! open, and the same line not again within a week of triage dropping it.

use super::*;

/// How long a line triage dropped stays proposed: triage dropped it, so a filer that re-proposes
/// it every pass would burn a judgement each time.
pub(super) const DROPPED_DAYS: i64 = 7;

// The ledger keeps a verdict a day past the window, so another host's drop is there for all of it.
const _: () = assert!(crate::intake_ledger::KEEP_DAYS > DROPPED_DAYS);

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

/// Whether the row keyed `key` for project `name`, worded `text`, is already proposed: an open
/// outbox line for `name` carries the key, or triage dropped the same line within
/// [`DROPPED_DAYS`] (a `dropped` event from the outbox or `name` whose words, tags aside, are
/// `text`'s, but not a page edit's, nor the close of a board row: a row done, dup or dropped
/// after it was filed holds nothing), or a sweep left it waiting in the project's Inbox (a
/// `moved` event with [`INBOXED_WHY`]), on this host or another (its verdicts are in the intake
/// ledger). A turn-away holds that line only, never the key: the key's next incident is worded
/// past it (`check(watch): x tripped since <day>` names its trip's day), and a drop of one trip
/// held every later trip's red for the window (ar-9640). An unkeyed line needs no lookup:
/// `outbox::append` writes an identical line once.
pub(super) fn proposed_earlier(p: &Profile, name: &str, key: &str, text: &str) -> Result<bool> {
    let tag = format!("#p:{name}");
    let open = crate::outbox::lines(p)?
        .iter()
        .any(|l| l.text.split_whitespace().any(|w| w == tag) && names_key(&l.text, key));
    if open {
        return Ok(true);
    }
    let cut = chrono::Local::now() - chrono::Duration::days(DROPPED_DAYS);
    let words = agent_core::lines::fold_line(text);
    let held = |e: &crate::ingest::Event| {
        crate::outbox::turned_away(e, name)
            && names_key(&e.text, key)
            && agent_core::lines::fold_line(&e.text) == words
            && chrono::DateTime::parse_from_rfc3339(&e.ts).is_ok_and(|t| t >= cut)
    };
    let local = crate::ingest::matching(p, |l| l.contains("dropped") || l.contains("moved"));
    if local.iter().any(held) {
        return Ok(true);
    }
    // Another host's triage keeps its verdicts in the synced intake ledger, not in this record.
    let today = chrono::Local::now().date_naive();
    let from = cut.date_naive();
    Ok(crate::intake_ledger::verdicts_elsewhere(p, from, today)
        .iter()
        .any(held))
}
