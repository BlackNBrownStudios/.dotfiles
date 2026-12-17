//! What the board says of an ask's task row, for `expire` (due.rs): the row the task works, whether
//! it was dropped with its work handed to no other row, and the asks open rows are still gated on.

use super::due::{queue_item, row_named, rows_named};
use super::reply::oneline;
use super::sys::{self, Env, Opt};
use crate::json;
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
    let r = sys::run(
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

/// The asks an open board row is gated on (`#ask/<id>`, lower case, as the feed's tags read), from
/// `notes board --json`; None when it could not be read.
pub(super) fn open_gates(notes: &str) -> Option<HashSet<String>> {
    let r = sys::run(&sys::with(notes, &["board", "--json"]), &Opt::quiet());
    if !r.ok() {
        return None;
    }
    let v = json::parse(&r.out)?;
    let mut gated = HashSet::new();
    for row in v.get("rows")?.items() {
        // The feed holds open and doing rows today; a closed row's leftover tag gates nothing.
        if row.get("state").and_then(json::Value::as_str) == Some("done") {
            continue;
        }
        for t in row.get("tags").map_or(&[][..], json::Value::items) {
            if let Some(id) = t.as_str().and_then(|t| t.strip_prefix("ask/")) {
                gated.insert(id.split('/').next().unwrap_or("").to_lowercase());
            }
        }
    }
    Some(gated)
}
