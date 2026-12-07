//! Log's Intake table: `GET /api/log/intake`, the chain event log grouped into lines
//! (`hub_core::intake_trace`), each with the steps it took. The last read is kept in the
//! event cache, and the URL's view narrows it here, so a keystroke re-reads nothing.
//! `GET /api/log/intake/hours` counts the same lines by hour for Flow's intake panel.

use crate::cache::EventCache;
use axum::extract::{Query, State};
use axum::Json;
use hub_core::intake_trace::{self, Gathered, Line, DAYS_DEFAULT, DAYS_MAX};
use hub_core::session_actions::System;
use hub_core::table::{self, View};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::Shared;

/// The watcher's kind for `ingest.jsonl`, the record every line here is read from.
const KINDS: [&str; 1] = ["outbox"];
/// The backstop for a read no event outdated, should the watcher be down.
const READ_FOR_SECS: u64 = 60;

/// The view keys carry the table's `i` prefix (table.js), the same in the URL and here.
#[derive(Deserialize, Default)]
pub struct Q {
    #[serde(default)]
    iq: String,
    #[serde(default)]
    is: String,
    #[serde(default)]
    isort: String,
    #[serde(default)]
    idir: String,
    #[serde(default)]
    ipg: String,
    /// The window in days; blank is `DAYS_DEFAULT`.
    #[serde(default)]
    idays: String,
}

impl Q {
    fn days(&self) -> u32 {
        self.idays
            .parse()
            .unwrap_or(DAYS_DEFAULT)
            .clamp(1, DAYS_MAX)
    }
}

pub struct Cache(EventCache<Gathered, READ_FOR_SECS, u32>);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Cache(EventCache::new(events, &KINDS, "intake"))
    }

    /// The lines of the last `days` days. A failed read is shown and read again on the next
    /// request, never kept.
    pub async fn gathered(&self, days: u32) -> Arc<Gathered> {
        self.0
            .get_if(
                days,
                move || intake_trace::read(&System, days),
                |g| g.errors.is_empty(),
            )
            .await
            .unwrap_or_else(|e| {
                Arc::new(Gathered {
                    errors: vec![e],
                    ..Gathered::default()
                })
            })
    }
}

/// The page of rows the view keeps, Intake's `layout::page_rows` a page.
fn shown(g: &Gathered, q: &Q) -> Value {
    let view = View::new::<Line>(&q.iq, &q.is, &q.isort, &q.idir);
    let (mut rows, mut table) = view.summary(&g.lines);
    let page = q.ipg.parse().unwrap_or(1);
    table::page(
        &mut rows,
        &mut table,
        page,
        hub_core::layout::page_rows("intake"),
    );
    json!({
        "rows": rows,
        "errors": g.errors,
        "days": q.days(),
        "table": table,
    })
}

pub async fn get(State(s): State<Shared>, Query(q): Query<Q>) -> Json<Value> {
    let g = s.intake.gathered(q.days()).await;
    Json(shown(&g, &q))
}

/// Flow's intake panel: the last `intake_trace::HOURS` hours of the same read, counted.
pub async fn hours(State(s): State<Shared>) -> Json<Value> {
    let g = s.intake.gathered(DAYS_DEFAULT).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    Json(json!({
        "hours": intake_trace::hours(&g.lines, now, intake_trace::HOURS),
        "errors": g.errors,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gathered() -> Gathered {
        let ev = |ts: &str, rest: &str| format!(r#"{{"ts":"2026-11-30T{ts}-08:00",{rest}}}"#);
        let log = [
            ev("10:00:00", r#""action":"capped","from":"demo","lane":"agent","text":"a check","why":"demo's board is full: 20 rows wait to start","stage":"intake""#),
            ev("10:10:00", r#""action":"filed","from":"demo","to":"demo","lane":"agent","text":"a fix","id":"de-1","stage":"intake""#),
        ]
        .join("\n");
        Gathered {
            lines: intake_trace::build(&log),
            errors: vec![],
        }
    }

    #[test]
    fn the_window_is_clamped_and_blank_is_the_default() {
        let q = |d: &str| Q {
            idays: d.into(),
            ..Q::default()
        };
        assert_eq!(q("").days(), DAYS_DEFAULT);
        assert_eq!(q("0").days(), 1);
        assert_eq!(q("99").days(), DAYS_MAX);
        assert_eq!(q("x").days(), DAYS_DEFAULT);
    }

    #[test]
    fn the_refused_line_leads_and_a_search_finds_it_by_its_reason() {
        let g = gathered();
        let v = shown(&g, &Q::default());
        assert_eq!(v["rows"][0]["state"], "refused");
        assert_eq!(v["rows"][0]["steps"][0]["tone"], "bad");
        assert_eq!(v["table"]["total"], 2);
        let q = Q {
            iq: "full board".into(),
            ..Q::default()
        };
        let v = shown(&g, &q);
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(
            v["rows"][0]["stopped"]
                .as_str()
                .map(|s| s.contains("20 rows wait")),
            Some(true)
        );
    }
}
