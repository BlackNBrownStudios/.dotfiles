//! The keyed outbox dedupe: a keyed automated row is proposed once while its outbox line is
//! open, and the same incident not again within a week of triage dropping it.

use super::*;

/// How long a line triage dropped stays proposed: triage dropped it, so a filer that re-proposes
/// it every pass would burn a judgement each time.
pub(super) const DROPPED_DAYS: i64 = 7;

// The ledger keeps a verdict a day past the window, so another host's drop is there for all of it.
const _: () = assert!(crate::intake_ledger::KEEP_DAYS > DROPPED_DAYS);

/// Whether `text` holds `key` as whole words: `check(watch): x` is not `check(watch): x-extra`,
/// but is `check(watch): x: cause` (punctuation ends the key as a space does).
pub(super) fn names_key(text: &str, key: &str) -> bool {
    key_at(text, key).is_some()
}

/// Where `text` first holds `key` as whole words (see [`names_key`]).
fn key_at(text: &str, key: &str) -> Option<usize> {
    let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(key).map(|(i, _)| i).find(|&i| {
        let before = text[..i].chars().next_back();
        let after = text[i + key.len()..].chars().next();
        before.is_none_or(char::is_whitespace) && after.is_none_or(|c| !word(c))
    })
}

/// The incident `text` names under `key`: the words right after the key, up to the first `:` or
/// `,` and tags aside (`check(watch): x tripped since <day>` gives the day), empty when the key
/// ends in `:` or nothing follows it. The payload past that (`fix(logs): a error <sig>: <raw
/// line>`, `fix(unit): u failed: <result>`) varies pass to pass and is not part of it; None when
/// `text` does not name the key.
fn incident(text: &str, key: &str) -> Option<String> {
    let i = key_at(text, key)?;
    if key.ends_with([':', ',']) {
        return Some(String::new());
    }
    let rest: Vec<&str> = text[i + key.len()..]
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    let rest = rest.join(" ");
    let marker = rest.split([':', ',']).next().unwrap_or_default();
    Some(agent_core::lines::fold_line(marker))
}

/// Whether the row keyed `key` for project `name`, worded `text`, is already proposed: an open
/// outbox line for `name` carries the key, or triage dropped the same incident within
/// [`DROPPED_DAYS`] (a `dropped` event from the outbox or `name` whose [`incident`] is `text`'s,
/// but not a page edit's, nor the close of a board row: a row done, dup or dropped after it was
/// filed holds nothing), or a sweep left it waiting in the project's Inbox (a `moved` event with
/// [`INBOXED_WHY`]), on this host or another (its verdicts are in the intake ledger). A turn-away
/// holds that incident only: a drop of one `tripped since <day>` trip held every later trip's red
/// for the window (ar-9640). A key whose lines carry no incident marker (`check(red): x is red`)
/// is still held whole. A turn-away of a line that was not critical never holds a critical one: a
/// watch shelved at normal that escalates in the same trip still gets its row (ar-10988). An
/// unkeyed line needs no lookup: `outbox::append` writes an identical
/// line once.
pub(super) fn proposed_earlier(p: &Profile, name: &str, key: &str, text: &str) -> Result<bool> {
    let tag = format!("#p:{name}");
    let open = crate::outbox::lines(p)?
        .iter()
        .any(|l| l.text.split_whitespace().any(|w| w == tag) && names_key(&l.text, key));
    if open {
        return Ok(true);
    }
    let cut = chrono::Local::now() - chrono::Duration::days(DROPPED_DAYS);
    let trip = incident(text, key);
    let critical = crate::gate::evidenced(text)?;
    let held = |e: &crate::ingest::Event| {
        crate::outbox::turned_away(e, name)
            && incident(&e.text, key).is_some_and(|t| trip.as_deref().is_none_or(|w| w == t))
            && chrono::DateTime::parse_from_rfc3339(&e.ts).is_ok_and(|t| t >= cut)
            && !(critical && matches!(crate::gate::evidenced(&e.text), Ok(false)))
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
