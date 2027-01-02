//! The lost closes: done items whose PR merged while their board row stayed open. Shared by bench,
//! which counts and names them (merged_open_rows, beside the landings that never closed their item), and dispatch, whose reap closes them (lostclose.rs).

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// `.outcome == "landed"`, the outcome agent-queue stamps on a done item.
pub fn landed(item: &Value) -> bool {
    item.at("outcome").as_str() == Some("landed")
}

/// jq's `fromdateiso8601`: `%Y-%m-%dT%H:%M:%SZ` and nothing else (a fraction fails, where
/// the queue's `ep` cuts it first).
pub(crate) fn fromdate(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if (0..b.len().saturating_sub(1)).any(|i| b[i] == b'.' && b[i + 1].is_ascii_digit()) {
        return None;
    }
    clock::iso_epoch(s)
}

/// `(<field> // "") | fromdateiso8601? // null` of an item.
pub(crate) fn stamp(item: &Value, field: &str) -> Option<i64> {
    item.at(field).as_str().and_then(fromdate)
}

/// jq's `rowkey`: the `<project>:<id>` board row an item works, its `row` or the `board:` it
/// came from; only a string counts (`rowkey | strings`).
pub(crate) fn rowkey(item: &Value) -> Option<String> {
    let row = item.at("row");
    if row.truthy() {
        return row.as_str().map(String::from);
    }
    item.at("from")
        .as_str()
        .and_then(|f| f.strip_prefix("board:"))
        .map(String::from)
}

/// The newest day a child of each parent was done in the window (the feed's done rows, a dup
/// close took no work), keyed by the lowercase parent id.
fn kid_closed(feed: &Value) -> HashMap<String, Value> {
    let mut out: HashMap<String, Value> = HashMap::new();
    for r in feed.at("done").items() {
        if r.at("state").as_str() != Some("done") || r.at("dup") != &Value::Null {
            continue;
        }
        let closed = r.at("closed");
        for tag in r
            .or("tags", &Value::Arr(vec![]))
            .items()
            .iter()
            .filter_map(Value::as_str)
        {
            let Some(parent) = tag.strip_prefix("of/") else {
                continue;
            };
            let slot = out
                .entry(parent.to_ascii_lowercase())
                .or_insert(Value::Null);
            if json::cmp(slot, closed).is_lt() {
                *slot = closed.clone();
            }
        }
    }
    out
}

/// What merged_open_rows reads of the queue and board: the rows an item works, the open rows
/// by key, the open parents and the day each parent's newest child closed.
struct Open<'a> {
    worked: HashSet<String>,
    open: HashMap<String, &'a Value>,
    parents: &'a Value,
    kids: HashMap<String, Value>,
}

fn open_reads<'a>(items: &Value, feed: &'a Value) -> Result<Option<Open<'a>>, String> {
    let parents = feed.at("open_of");
    if !matches!(parents, Value::Obj(_)) {
        return Ok(None);
    }
    let mut worked = HashSet::new();
    for it in items.items() {
        worked.extend(rowkey(it).map(|k| k.to_ascii_lowercase()));
        let takes = match it.at("takes") {
            t if !t.truthy() => "",
            Value::Str(t) => t.as_str(),
            _ => return Err("chain-links: an item's takes is no string".into()),
        };
        worked.extend(
            takes
                .split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_ascii_lowercase),
        );
    }
    let open = feed
        .at("rows")
        .items()
        .iter()
        .map(|r| {
            (
                format!("{}:{}", r.at("project").text(), r.at("id").text()),
                r,
            )
        })
        .collect();
    Ok(Some(Open {
        worked,
        open,
        parents,
        kids: kid_closed(feed),
    }))
}

/// Whether the landed item that finished at `f` left its row `key` open by a lost close. An epic
/// row never is: notes refuses a PR as an epic's proof (settle.rs check_epic_proof), so its close is
/// the outcome check landed_unverified counts (ar-9890: #6297 and #6407 named epic ar-10441). The
/// test is agent_core::rows::is_epic on the feed's `type`, which notes reads only from a typed
/// `epic(<area>): ` prefix, so a bare `epic:` row, which a PR does close, still counts.
/// Nor is a row another open item works or takes, in any state: it is that item's to close (ar-6521). Nor one an
/// open row names as its `#of/` parent: `ptask done` refuses a row with open children, so the landing's close was
/// refused by design (ar-6771). Nor a `#requested` row with a child done on or after the item's finish day: the
/// close went to its children, and notes keeps such a parent open past them on its own work.
fn lost_close(o: &Open, reopens: &Value, key: &str, f: Option<i64>) -> bool {
    let Some(row) = o.open.get(key) else {
        return false;
    };
    if agent_core::rows::is_epic(row.at("type").as_str()) {
        return false;
    }
    let id = key.rsplit(':').next().unwrap_or("").to_ascii_lowercase();
    if o.worked.contains(&key.to_ascii_lowercase()) || o.parents.at(&id) != &Value::Null {
        return false;
    }
    let Some(f) = f else { return true };
    let seen = reopens
        .at(key)
        .as_f64()
        .unwrap_or(0.0)
        .max(fleet_store::row_tags::reopened_at(row) as f64);
    if seen > f as f64 {
        return false;
    }
    let newest = o.kids.get(&id).unwrap_or(&Value::Null);
    let newest = if newest.truthy() {
        newest.clone()
    } else {
        Value::Str(String::new())
    };
    row.at("requested") != &Value::Bool(true)
        || json::cmp(&newest, &Value::Str(clock::local_day(f))).is_lt()
}

/// What [`lost_closes`] reads: the active items, the done ones, the board feed, the reopens by row,
/// and the finish times it covers, both ends in.
pub(crate) struct Landings<'a> {
    pub(crate) items: &'a Value,
    pub(crate) done: &'a Value,
    pub(crate) feed: &'a Value,
    pub(crate) reopens: &'a Value,
    pub(crate) from: i64,
    pub(crate) to: i64,
}

/// The done items with merge proof whose row is still open, each with its `<project>:<id>` row: not
/// reopened after the item finished, no item works it, no open row names it parent, no epic. The one
/// rule of merged_open_rows, its named rows and the reap that closes them (dispatch/lostclose.rs).
/// None when the feed does not say which rows are parents.
pub(crate) fn lost_closes<'a>(
    l: &Landings<'a>,
) -> Result<Option<Vec<(String, &'a Value)>>, String> {
    let Some(o) = open_reads(l.items, l.feed)? else {
        return Ok(None);
    };
    let mut out = vec![];
    for it in l.done.items().iter().filter(|i| landed(i)) {
        let f = stamp(it, "finished");
        if f.is_some_and(|f| f < l.from || f > l.to) {
            continue;
        }
        if let Some(key) = rowkey(it).filter(|k| lost_close(&o, l.reopens, k, f)) {
            out.push((key, it));
        }
    }
    Ok(Some(out))
}
