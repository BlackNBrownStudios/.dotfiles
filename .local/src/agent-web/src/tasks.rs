//! The Tasks tab: every task at every stage as one list (`hub_core::tasks::all`, ar-8178, epic
//! ar-7961), filtered and sorted here by `hub_core::table` so the page only draws. The three
//! stores keep their writers; this reads each through the cache that already holds it (the board
//! feed, the queue, the inbox review, fleet-dispatch's candidates), so it adds no read of its own.
//!
//! Each row carries `actions`: the names `flow.json` gives its stage, the same ones the rail
//! serves, so a row shows what its stage allows wherever it is drawn.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::intake_review::Line;
use hub_core::layout;
use hub_core::queue::{Candidate, Item};
use hub_core::table::{self, View};
use hub_core::tasks::{self, Feed, Row, Sources};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{bad, ApiResult, Shared};

/// The table view, the keys the page keeps in its URL (`hub_core::table`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TasksQuery {
    q: String,
    s: String,
    sort: String,
    dir: String,
    pg: String,
}

/// What the answer reads, each as its cache gave it.
struct Read<'a> {
    feed: &'a Feed,
    items: &'a [Item],
    inbox: &'a [Line],
    candidates: &'a [Candidate],
    /// The registry's actions by state id, none when it could not be read (`errors` says why).
    actions: &'a std::collections::BTreeMap<String, Vec<String>>,
    /// Why a part could not be read; the rest still shows.
    errors: Vec<String>,
    /// Epoch seconds of the local midnight: the done items shown are today's.
    midnight: i64,
}

/// The first chip of a table is the view it opens on. Here that keeps every task, not the Board's
/// human rows (`Row::in_default`, which a row with a stage widens), so it says so; the chip is
/// told apart by position, never by its name, so the page's reads do not change.
use tasks::count::EVERY_TASK as FIRST_CHIP;

fn shown(r: &Read, q: &TasksQuery) -> Value {
    let rows = tasks::all(&Sources {
        feed: r.feed,
        items: r.items,
        inbox: r.inbox,
        candidates: r.candidates,
        done_since: r.midnight,
    });
    let view = View::new::<Row>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut kept, mut table) = view.summary(&rows);
    table::page(
        &mut kept,
        &mut table,
        q.pg.parse().unwrap_or(1),
        layout::page_rows("tasks"),
    );
    if let Some(first) = table.states.first_mut() {
        first.name = FIRST_CHIP.into();
    }
    let tree = view.chip_order::<Row>().is_some();
    let rows: Vec<Value> = kept
        .iter()
        .map(|t| {
            let mut v = json!(t);
            v["key"] = json!(t.key());
            v["when"] = json!(t.when());
            v["owner"] = json!(t.who());
            v["depth"] = json!(if tree { t.depth } else { 0 });
            v["actions"] = json!(r.actions.get(&t.stage).cloned().unwrap_or_default());
            v
        })
        .collect();
    let count = tasks::count::words(&q.s, &table.states, table.shown);
    json!({
        "today": r.feed.today,
        "count": count,
        "rows": rows,
        "errors": r.errors,
        "table": table,
    })
}

pub async fn get(State(s): State<Shared>, Query(q): Query<TasksQuery>) -> ApiResult<Json<Value>> {
    let (feed, (items, items_err), inbox, cands) = tokio::join!(
        crate::board::kept(),
        s.queue.items(),
        s.inbox.gathered(),
        crate::queue::read_candidates()
    );
    let feed = feed.map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    let feed = feed
        .as_ref()
        .as_ref()
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e.clone()))?;
    let mut errors: Vec<String> = items_err.into_iter().chain(inbox.errors.clone()).collect();
    let candidates = match &cands {
        Ok(c) => c.rows.as_slice(),
        Err((_, e)) => {
            errors.push(format!("candidates: {e}"));
            &[]
        }
    };
    // The registry is read from disk on each call, so off the runtime's threads.
    let registry = tokio::task::spawn_blocking(hub_core::stage_switch::registry)
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    let actions = match registry {
        Ok(reg) => reg
            .states
            .into_iter()
            .filter(|st| !st.actions.is_empty())
            .map(|st| (st.id, st.actions))
            .collect(),
        Err(e) => {
            errors.push(e);
            Default::default()
        }
    };
    let read = Read {
        feed,
        items: &items,
        inbox: &inbox.lines,
        candidates,
        actions: &actions,
        errors,
        midnight: hub_core::text::local_day_start(chrono::Utc::now().timestamp()),
    };
    Ok(Json(shown(&read, &q)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::queue::State;
    use std::collections::BTreeMap;

    fn query(q: &str, pg: &str) -> TasksQuery {
        TasksQuery {
            q: q.into(),
            pg: pg.into(),
            ..TasksQuery::default()
        }
    }

    fn answer(q: &TasksQuery) -> Value {
        let feed = Feed {
            rows: vec![
                Row {
                    project: Some("dotfiles".into()),
                    lane: "agent".into(),
                    state: "open".into(),
                    id: Some("ar-1".into()),
                    text: "fix(x): one".into(),
                    raw: "- [ ] one".into(),
                    ..Row::default()
                },
                Row {
                    project: Some("dotfiles".into()),
                    lane: "human".into(),
                    state: "open".into(),
                    id: Some("ar-2".into()),
                    text: "fix(x): two".into(),
                    raw: "- [ ] two".into(),
                    ..Row::default()
                },
            ],
            today: "2026-12-07".into(),
            ..Feed::default()
        };
        let items = [Item {
            slug: "s1".into(),
            state: State::Running,
            project: "dotfiles".into(),
            row: Some("dotfiles:ar-1".into()),
            ..Item::default()
        }];
        let inbox = [Line {
            from: "outbox".into(),
            lane: None,
            raw: "a thought".into(),
            text: "a thought".into(),
            source: "capture".into(),
            since: None,
            held: None,
            hash: None,
            says: None,
            off: false,
        }];
        let actions: BTreeMap<String, Vec<String>> =
            BTreeMap::from([("running".to_string(), vec!["interrupt".to_string()])]);
        shown(
            &Read {
                feed: &feed,
                items: &items,
                inbox: &inbox,
                candidates: &[],
                actions: &actions,
                errors: vec![],
                midnight: 0,
            },
            q,
        )
    }

    fn stages(v: &Value) -> Vec<String> {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["stage"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_first_chip_lists_every_task_at_every_stage_once() {
        let v = answer(&query("", ""));
        let mut got = stages(&v);
        got.sort();
        assert_eq!(got, ["backlog", "inbox", "running"], "{v}");
        assert_eq!(v["table"]["states"][0]["name"], FIRST_CHIP);
        assert_eq!(v["table"]["state"], "");
    }

    #[test]
    fn a_stage_term_keeps_that_stage_and_its_rows_carry_its_actions() {
        let v = answer(&query("stage:running", ""));
        assert_eq!(stages(&v), ["running"]);
        assert_eq!(v["rows"][0]["actions"], json!(["interrupt"]));
        assert_eq!(v["rows"][0]["key"], "ar-1");
        let none = answer(&query("stage:backlog", ""));
        assert_eq!(
            none["rows"][0]["actions"],
            json!([]),
            "no actions in the map"
        );
    }

    #[test]
    fn the_stage_and_source_are_facets() {
        let v = answer(&query("", ""));
        let facets: Vec<&str> = v["table"]["facets"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["key"].as_str())
            .collect();
        assert!(
            facets.contains(&"stage") && facets.contains(&"source"),
            "{facets:?}"
        );
    }
}
