//! Who did what: each merged PR's author and reviewer, each closed trainee row's outcome
//! (`trainee`), and the per-agent tally (`work.by_agent`), all from `agent-queue list`.

use super::{epoch, filled, items_mut, or_null, run_lines, seam};
use fleet_base::json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The tally's columns, zero until a PR or a row counts.
pub(super) const COLS: [&str; 4] = ["merged", "waiting_review", "sent_back", "failed"];
/// A PR no queue item carries has no author to credit.
const NO_ITEM: &str = "no item";
/// An item that carries a PR but records no agent.
const UNKNOWN: &str = "unknown";

/// The day, `[start, end)`, and whether it is still today.
pub(super) struct Window {
    pub start: i64,
    pub end: i64,
    pub live: bool,
}

/// `v.key` as text, empty when it says nothing.
fn text(v: &Value, key: &str) -> String {
    match v.at(key) {
        x if filled(x) => x.text(),
        _ => String::new(),
    }
}

/// harness:model of the run an item records, the harness alone while it has no model.
fn label(item: &Value) -> Value {
    let (agent, model) = (text(item, "agent"), text(item, "model"));
    match (agent.is_empty(), model.is_empty()) {
        (true, _) => Value::Null,
        (_, true) => Value::Str(agent),
        _ => Value::Str(format!("{agent}:{model}")),
    }
}

/// The diff is the trainee's: its item still names the trainee's harness (a batch review lands or
/// sends it back), or a lander session carries the trainee's PR. A row sent back is Claude's now.
fn trainee_authored(item: &Value) -> bool {
    let pair = text(item, "trainee");
    let harness = pair.split(':').next().unwrap_or("");
    let ran_it = label(item).as_str() == Some(&pair)
        || (!filled(item.at("model")) && item.at("agent").as_str() == Some(harness));
    !pair.is_empty() && (ran_it || filled(item.at("pr_owner")))
}

fn is_batch(item: &Value) -> bool {
    text(item, "tags")
        .split_whitespace()
        .any(|t| t == "trainee-batch")
}

/// Each trainee row's slug to the harness:model of the batch review naming it (`## Queue item
/// <slug>` lines of its brief), the newest batch winning.
fn reviewers(items: &[Value]) -> BTreeMap<String, Value> {
    let mut batches: Vec<&Value> = items.iter().filter(|i| is_batch(i)).collect();
    batches.sort_by_key(|b| text(b, "queued"));
    let mut out = BTreeMap::new();
    for b in batches {
        for line in text(b, "task").lines() {
            let slug = line
                .strip_prefix("## Queue item ")
                .and_then(|r| r.split(char::is_whitespace).next())
                .filter(|s| !s.is_empty());
            if let Some(slug) = slug {
                out.insert(slug.to_string(), label(b));
            }
        }
    }
    out
}

fn reviewer(item: &Value, by_batch: &BTreeMap<String, Value>) -> Value {
    if filled(item.at("pr_owner")) {
        return label(item);
    }
    by_batch
        .get(&text(item, "slug"))
        .cloned()
        .unwrap_or(Value::Null)
}

/// What became of a trainee row, when it counts on this day: waiting for its review (live only, a
/// row waits now), or closed in the window as merged, sent back to Claude, or failed.
fn outcome(item: &Value, w: &Window) -> Option<&'static str> {
    let state = text(item, "state");
    if state == "review" {
        // A row Claude is redoing waits on no one's review but its own.
        return (w.live && trainee_authored(item)).then_some("waiting_review");
    }
    let finished = epoch(&text(item, "finished"))?;
    if state != "done" || finished < w.start as f64 || finished >= w.end as f64 {
        return None;
    }
    if !trainee_authored(item) {
        return Some("sent_back");
    }
    if text(item, "status") == "failed" {
        // A provider or quota end too: the trainee view names it in why.
        return Some("failed");
    }
    (text(item, "outcome") == "landed").then_some("merged")
}

fn trainee_rows(items: &[Value], by_batch: &BTreeMap<String, Value>, w: &Window) -> Vec<Value> {
    let mut rows = Vec::new();
    for item in items {
        if !filled(item.at("trainee")) || is_batch(item) {
            continue;
        }
        let Some(outcome) = outcome(item, w) else {
            continue;
        };
        let reviewed = trainee_authored(item) && matches!(outcome, "merged" | "waiting_review");
        let slug = text(item, "slug");
        let row = match text(item, "row") {
            r if r.is_empty() => slug.clone(),
            r => r,
        };
        rows.push(Value::obj(vec![
            ("slug", Value::Str(slug)),
            (
                "row",
                Value::Str(row.rsplit(':').next().unwrap_or("").to_string()),
            ),
            ("author", item.at("trainee").clone()),
            ("outcome", Value::Str(outcome.into())),
            ("pr", or_null(item.at("pr"))),
            ("finished", or_null(item.at("finished"))),
            (
                "reviewer",
                if reviewed {
                    reviewer(item, by_batch)
                } else {
                    Value::Null
                },
            ),
            ("why", or_null(item.at("end_reason"))),
        ]));
    }
    // A row still waiting has no finish, and goes last.
    rows.sort_by_key(|r| {
        let at = text(r, "finished");
        (if at.is_empty() { "~".into() } else { at }, text(r, "slug"))
    });
    rows
}

/// The per-agent tally of the record's merged PRs and trainee rows.
pub(super) fn by_agent(record: &Value) -> Value {
    let mut out = Value::Obj(Vec::new());
    let mut add = |who: &str, col: &str| {
        let mut cell = match out.at(who) {
            Value::Null => Value::obj(COLS.iter().map(|c| (*c, Value::Num(0.0))).collect()),
            cell => cell.clone(),
        };
        cell.put(col, Value::Num(cell.at(col).f() + 1.0));
        out.put(who, cell);
    };
    for pr in record.at("merged").items() {
        let who = match text(pr, "author") {
            a if !a.is_empty() => a,
            _ if filled(pr.at("by")) => UNKNOWN.into(),
            _ => NO_ITEM.into(),
        };
        add(&who, "merged");
    }
    for row in record.at("trainee").items() {
        // A merged row is its PR, already counted.
        let outcome = text(row, "outcome");
        if outcome != "merged" {
            add(&text(row, "author"), &outcome);
        }
    }
    out
}

/// Set `author` and `reviewer` on each of merged[] and the record's trainee[]; returns
/// work.by_agent. The queue item that carries a PR (merged[].by) names its author: the trainee's
/// pair for a diff a batch review or a lander landed, else the harness:model of the item's own run.
pub(super) fn credit(record: &mut Value, prev: &Value, w: &Window) -> Result<Value, String> {
    let date = record.at("date").text();
    let argv = seam(
        "DAYLOG_QUEUE_CMD",
        &["list", "--json", "--state", "all", "--since", &date],
    )?;
    apply(record, prev, &run_lines(&argv)?, w);
    Ok(by_agent(record))
}

pub(super) fn apply(record: &mut Value, prev: &Value, items: &[Value], w: &Window) {
    let by_slug: BTreeMap<String, &Value> = items
        .iter()
        .map(|i| (text(i, "slug"), i))
        .filter(|(slug, _)| !slug.is_empty())
        .collect();
    let by_batch = reviewers(items);
    for pr in items_mut(record, "merged") {
        let (mut author, mut by) = (Value::Null, Value::Null);
        if let Some(item) = by_slug.get(&text(pr, "by")) {
            author = label(item);
            if trainee_authored(item) {
                author = item.at("trainee").clone();
                by = reviewer(item, &by_batch);
            }
        }
        pr.put("author", author);
        pr.put("reviewer", by);
    }
    let mut rows = trainee_rows(items, &by_batch, w);
    if !w.live {
        // A past day keeps the rows it last saw waiting: nothing is queried for a day that is over.
        let closed: BTreeSet<String> = rows.iter().map(|r| text(r, "slug")).collect();
        rows.extend(
            prev.at("trainee")
                .items()
                .iter()
                .filter(|r| {
                    text(r, "outcome") == "waiting_review" && !closed.contains(&text(r, "slug"))
                })
                .cloned(),
        );
    }
    record.put("trainee", Value::Arr(rows));
}

/// The queue could not be read: the PRs and rows the last record held keep their credits.
pub(super) fn keep(record: &mut Value, prev: &Value) {
    let key = |pr: &Value| (pr.at("repo").text(), pr.at("number").text());
    let held: BTreeMap<_, _> = prev
        .at("merged")
        .items()
        .iter()
        .map(|m| (key(m), m))
        .collect();
    for pr in items_mut(record, "merged") {
        let old = held.get(&key(pr)).copied().unwrap_or(&Value::Null);
        pr.put("author", old.at("author").clone());
        pr.put("reviewer", old.at("reviewer").clone());
    }
    record.put("trainee", prev.at("trainee").clone());
}
