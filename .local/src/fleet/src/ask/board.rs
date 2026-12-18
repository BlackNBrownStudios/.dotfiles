//! What the board says of an ask's task row, for `expire` (due.rs): the row the task works, whether
//! it was dropped with its work handed to no other row, and what each ask blocks (`read_blocks`).

use super::due::{queue_item, row_named, rows_named, SHEET_Q};
use super::reply::oneline;
use super::sys::{self, Env, Opt};
use crate::json;
use crate::queue::store;
use agent_core::ask_blocks::{self, Blocks};
use agent_core::asks::Ask;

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

/// What each ask blocks (agent-core `ask_blocks`): the open rows of `<notes> board --json --later`
/// (both owners, every profile, a later release's rows too) and the active items under the queue
/// dir (`AGENT_QUEUE_DIR`, else the store's). None when the board could not be read, so a caller
/// parks and closes nothing on a failed read.
pub(super) fn read_blocks(notes: &str) -> Option<Blocks> {
    let r = sys::run(
        &sys::with(notes, &["board", "--json", "--later"]),
        &Opt::quiet(),
    );
    if !r.ok() {
        return None;
    }
    let mut b = blocks_of(&r.out)?;
    let dir = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue");
    for state in store::ACTIVE {
        for f in store::items_in(&dir.join(state)) {
            let h = |k: &str| store::header(&f, k).unwrap_or_default();
            let (tags, after) = (h("tags"), h("after"));
            let holds: Vec<&str> = tags
                .split_whitespace()
                .filter_map(|t| t.strip_prefix("ask:"))
                .map(|a| a.split('=').next().unwrap_or(a))
                .collect();
            let after: Vec<&str> = after.split([' ', ',']).collect();
            let row = crate::queue::hold::item_row(&f.to_string_lossy());
            b.item(&h("slug"), Some(row.as_str()), &holds, &after);
        }
    }
    Some(b)
}

/// The rows of the board feed's text in a `Blocks`; None when it is no feed (no `rows` array).
fn blocks_of(feed: &str) -> Option<Blocks> {
    let v = json::parse(feed)?;
    if !matches!(v.at("rows"), json::Value::Arr(_)) {
        return None;
    }
    let mut b = Blocks::default();
    for row in v.at("rows").items().iter().chain(v.at("later").items()) {
        // The feed holds open and doing rows today; a closed row's leftover tag gates nothing.
        if row.get("state").and_then(json::Value::as_str) == Some("done") {
            continue;
        }
        let tags: Vec<&str> = row
            .at("tags")
            .items()
            .iter()
            .filter_map(|t| t.as_str())
            .collect();
        b.row(
            row.get("id").and_then(json::Value::as_str).unwrap_or(""),
            &tags,
        );
    }
    Some(b)
}

/// Why ask `a` must not be parked: the work that waits on it, or a board that could not be read;
/// None when nothing waits on it.
pub(super) fn park_refusal(env: &Env, a: &Ask) -> Option<String> {
    let id = a.get("id");
    match env.blocked_by(a) {
        None => Some(format!(
            "the board could not be read, so {id} stays unparked: no park hides work that waits on it"
        )),
        Some(w) if w.is_empty() => None,
        Some(w) => Some(format!(
            "{id} blocks {} ({}); a park would hide it from Needs you, so answer or cancel it",
            w.len(),
            ask_blocks::named(&w, 5)
        )),
    }
}

/// Whether any work waits on the ask (`Env::blocked_by`); None when the board could not be read.
pub(super) fn blocks_any(env: &Env, ask: &Ask) -> Option<bool> {
    Some(!env.blocked_by(ask)?.is_empty())
}

/// The exit `line` gives a decision sheet that takes no line: 1 when other work waits behind a row
/// on it (`Blocks::behind`), 3 when the board could not be read; None for an ask that is no sheet,
/// or a sheet no work waits behind. Such a row keeps a sheet to itself, so its ask stays one decision
/// that names what waits on it and sorts first in Needs you, never one line among many (ar-8625 sat
/// on a shared sheet with 29 rows behind it; plan swift-panda P3). fleet-dispatch's `sheet_put`
/// gates the row before it adds the line, so the row's own wait counts, and on 1 it tries the next
/// sheet or opens one.
pub(super) fn sheet_shut(env: &Env, a: &Ask) -> Option<i32> {
    // A closed sheet is refused under the lock; it needs no board read.
    if !a.get("question").starts_with(SHEET_Q) || a.get("status") != "pending" {
        return None;
    }
    let id = a.get("id");
    let Some(b) = env.blocks() else {
        eprintln!("agent-ask line: the board could not be read, so nothing added to sheet {id}");
        return Some(3);
    };
    let w = b.behind(id);
    if w.is_empty() {
        return None;
    }
    eprintln!(
        "agent-ask line: other work waits behind a row on sheet {id} ({}), so it takes no other line",
        ask_blocks::named(&w, 5)
    );
    Some(1)
}

#[cfg(test)]
mod tests {
    use super::blocks_of;

    #[test]
    fn a_rows_ask_gate_names_its_ask_whatever_option_follows() {
        let feed = r#"{"rows":[{"id":"al-1","tags":["of/al-14","ask/vu0t9l/project"]},{"id":"al-2","tags":["ask/ab1"]},{"id":"al-3","tags":["askew/x","after/al-2"]},{"id":"al-4","state":"done","tags":["ask/gone"]}],"later":[{"id":"al-5","tags":["ask/LaT3r/a/b"]}]}"#;
        let b = blocks_of(feed).unwrap();
        assert_eq!(b.on("vu0t9l", ""), ["al-1"]);
        assert_eq!(
            b.on("AB1", ""),
            ["al-2", "al-3"],
            "a row after a gated row waits too"
        );
        assert_eq!(b.on("lat3r", ""), ["al-5"]);
        assert!(b.on("gone", "").is_empty(), "a done row waits on nothing");
        assert!(blocks_of(r#"{"rows":[]}"#).is_some());
        // No feed is no proof that no row waits: the caller parks and closes nothing.
        assert!(blocks_of("").is_none());
        assert!(blocks_of(r#"{"today":"x"}"#).is_none());
    }
}
