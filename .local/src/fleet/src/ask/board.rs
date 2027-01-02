//! What the board says of an ask's task row, for `expire` (due.rs): the row the task works, whether
//! it was dropped with its work handed to no other row, and the asks open rows are still gated on.

use super::due::{queue_item, row_named, rows_named};
use super::sys::{self, Env};
use crate::child::{self, Opt};
use crate::store::text::oneline;
use fleet_base::json;
use std::collections::HashSet;

/// The board row an ask's task works: the task itself when it is a row id, else its queue item's
/// `row:` (`<project>:<id>`). None for no task, or an item the queue does not show.
pub(super) fn task_row(env: &Env, codes: &[String], task: &str) -> Option<String> {
    if task.is_empty() {
        return None;
    }
    let is_row = |s: &str| row_named(codes, s).as_deref() == Some(s);
    if is_row(task) {
        return Some(task.to_string());
    }
    let v = queue_item(env, task)?;
    let row = v.get("row")?.as_str()?;
    let id = row.rsplit_once(':').map_or(row, |(_, id)| id);
    is_row(id).then(|| id.to_string())
}

/// The drop's words of `row` (`notes board --json --id`), one line, when it is dropped and handed
/// its work to no other row: not dup-closed, and its words name no other row, no move and no split
/// (`split -> ar-8709, ar-8710`, `moved: improvements.md`). None for an open, done or unread row. The
/// feed can list one id more than once (a reopened row beside its old drop): every copy must be a plain
/// drop, as queue/board.rs `states` ranks open over done over dup over dropped.
pub(super) fn row_dropped(notes: &str, codes: &[String], row: &str) -> Option<String> {
    let r = child::run(
        &sys::with(notes, &["board", "--json", "--id", row]),
        &Opt::quiet(),
    );
    if !r.ok() {
        return None;
    }
    let v = json::parse(&r.out)?;
    let mut words = None;
    for it in v.get("rows")?.items() {
        if it.get("id").and_then(json::Value::as_str) != Some(row) {
            continue;
        }
        if it.get("state").and_then(json::Value::as_str) != Some("done")
            || it.get("dup").is_some_and(|d| *d != json::Value::Null)
        {
            return None;
        }
        let w = drop_words(it.get("marker").and_then(json::Value::as_str).unwrap_or(""))?;
        words.get_or_insert(w);
    }
    let why = words?;
    let lower = why.to_lowercase();
    let handed = lower.starts_with("moved")
        || lower.starts_with("split")
        || why.contains("->")
        || rows_named(codes, &why).iter().any(|r| r != row);
    let why: String = why.chars().filter(|c| *c != '#').take(160).collect();
    (!handed).then_some(why)
}

/// The words after `dropped:` in a row's marker, one line; None when it is no drop.
fn drop_words(marker: &str) -> Option<String> {
    let at = marker
        .match_indices("dropped:")
        .find(|(i, _)| *i == 0 || marker.as_bytes()[i - 1] == b' ')?
        .0;
    Some(oneline(marker[at + "dropped:".len()..].trim()))
}

/// The asks an open board row is gated on (`#ask/<id>[/<option>...]`, lower case, as the feed's
/// `tags` read), from `<notes> board --json --later`: both owners, every profile, a later release's
/// rows too. None when it could not be read.
pub(super) fn open_gates(notes: &str) -> Option<HashSet<String>> {
    let r = child::run(
        &sys::with(notes, &["board", "--json", "--later"]),
        &Opt::quiet(),
    );
    if !r.ok() {
        return None;
    }
    gates_of(&r.out)
}

/// `open_gates` of the feed's text; None when it is no feed (no `rows` array).
fn gates_of(feed: &str) -> Option<HashSet<String>> {
    let v = json::parse(feed)?;
    if !matches!(v.at("rows"), json::Value::Arr(_)) {
        return None;
    }
    let mut gated = HashSet::new();
    for row in v.at("rows").items().iter().chain(v.at("later").items()) {
        // The feed holds open and doing rows today; a closed row's leftover tag gates nothing.
        if row.get("state").and_then(json::Value::as_str) == Some("done") {
            continue;
        }
        for t in row.at("tags").items() {
            if let Some(id) = t.as_str().and_then(|t| t.strip_prefix("ask/")) {
                let id = id.split('/').next().unwrap_or("");
                if !id.is_empty() {
                    gated.insert(id.to_lowercase());
                }
            }
        }
    }
    Some(gated)
}

#[cfg(test)]
mod tests {
    use super::gates_of;

    #[test]
    fn a_rows_ask_gate_names_its_ask_whatever_option_follows() {
        let feed = r#"{"rows":[{"tags":["of/al-14","ask/vu0t9l/line"]},{"tags":["ask/ab1"]},{"tags":["askew/x","after/ask-1"]},{"state":"done","tags":["ask/gone"]}],"later":[{"tags":["ask/LaT3r/a/b"]}]}"#;
        let g = gates_of(feed).unwrap();
        let mut ids: Vec<&str> = g.iter().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["ab1", "lat3r", "vu0t9l"]);
        assert_eq!(gates_of(r#"{"rows":[]}"#).map(|g| g.len()), Some(0));
        // No feed is no proof that no row waits: the caller parks and closes nothing.
        assert!(gates_of("").is_none());
        assert!(gates_of(r#"{"today":"x"}"#).is_none());
    }

    #[test]
    fn a_drops_words_follow_its_mark_wherever_the_mark_stands() {
        use super::drop_words;
        assert_eq!(
            drop_words("dropped: no longer wanted"),
            Some("no longer wanted".into())
        );
        assert_eq!(
            drop_words("2026-12-30 dropped: stale"),
            Some("stale".into())
        );
        assert_eq!(drop_words("undropped: x"), None);
        assert_eq!(drop_words("done: x"), None);
    }
}
