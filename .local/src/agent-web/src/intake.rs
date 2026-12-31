//! Flow's intake trace: `GET /api/log/intake`, the chain event log grouped into lines
//! (`hub_core::intake_trace`), each with the steps it took, drawn under the intake link's gates
//! (the path keeps the `log` of its first home, so old callers still read it).
//! The last read is kept in the event cache, and the URL's view narrows it here, so a keystroke
//! re-reads nothing. `GET /api/log/intake/hours` counts the same lines by hour for the same panel.
//! `GET /api/intake/twins` is an opened inbox line's twins (`hub_core::intake_review::twins`), read
//! only when the reader opens the line (triage.js).

use crate::cache::EventCache;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::flow::gates;
use hub_core::intake_review;
use hub_core::intake_trace::{self, Gathered, DAYS_DEFAULT, DAYS_MAX};
use hub_core::session_actions::System;
use hub_core::table::Keys;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::{bad, ApiResult, Shared};

/// The watcher's kind for `ingest.jsonl`, the record every line here is read from.
const KINDS: [&str; 1] = ["outbox"];
/// The backstop for a read no event outdated, should the watcher be down.
const READ_FOR_SECS: u64 = 60;

/// The window in days the page asks for (`itdays`, beside the table's `it` view keys); blank or
/// unreadable is `DAYS_DEFAULT`.
fn days(q: &HashMap<String, String>) -> u32 {
    q.get("itdays")
        .and_then(|d| d.parse().ok())
        .unwrap_or(DAYS_DEFAULT)
        .clamp(1, DAYS_MAX)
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
                    errors: vec![hub_core::display::Shown::note(&e)],
                    ..Gathered::default()
                })
            })
    }
}

/// The page of rows the view keeps, Intake's `layout::page_rows` a page.
fn shown(g: &Gathered, q: &HashMap<String, String>) -> Value {
    let (rows, table) =
        Keys::of(q, "it").shown_page(&g.lines, hub_core::layout::page_rows("intake"));
    json!({
        "rows": rows,
        "errors": g.errors,
        "days": days(q),
        "table": table,
    })
}

/// The view keys carry the table's `it` prefix (table.js), the same in the URL and here: Flow's
/// triage table holds `i`.
pub async fn get(State(s): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let g = s.intake.gathered(days(&q)).await;
    Json(shown(&g, &q))
}

/// Flow's intake panel: the last `intake_trace::HOURS` hours of the same read, counted and
/// described once (`hub_core::flow::gates::hours`).
pub async fn hours(State(s): State<Shared>) -> Json<Value> {
    let g = s.intake.gathered(DAYS_DEFAULT).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    Json(hours_page(&g, now))
}

/// An opened line's twins: `profile` and `p` name the project whose rows it is checked against,
/// `t` is its words. A name no project has is refused before any command runs.
pub async fn twins(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let arg = |k: &str| q.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    let (profile, project, text) = (arg("profile"), arg("p"), arg("t"));
    let read =
        crate::cache::off(move || intake_review::twins(&System, &profile, &project, &text)).await;
    match read {
        Ok(Ok(twins)) => Ok(Json(json!({ "twins": twins }))),
        Ok(Err(e)) => Err(bad(StatusCode::BAD_GATEWAY, e)),
        Err(e) => Err(bad(StatusCode::INTERNAL_SERVER_ERROR, e)),
    }
}

fn hours_page(g: &Gathered, now: i64) -> Value {
    let counted = intake_trace::hours(&g.lines, now, intake_trace::HOURS);
    json!({ "page": [gates::hours(&counted, &g.errors)] })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gathered() -> Gathered {
        let ev = |ts: &str, rest: &str| format!(r#"{{"ts":"2026-11-30T{ts}-08:00",{rest}}}"#);
        let log = [
            ev("10:00:00", r#""action":"capped","from":"demo","lane":"agent","text":"a check","why":"demo has taken its 10 new agent rows for today","stage":"intake""#),
            ev("10:10:00", r#""action":"filed","from":"demo","to":"demo","lane":"agent","text":"a fix","id":"de-1","stage":"intake""#),
        ]
        .join("\n");
        Gathered {
            lines: intake_trace::build(&log),
            errors: vec![],
        }
    }

    #[test]
    fn the_hours_answer_is_the_shared_description_alone() {
        let v = hours_page(&gathered(), 1_800_000_000);
        assert_eq!(v["page"][0]["id"], "intake-hours");
        assert!(
            v.get("hours").is_none(),
            "the raw counts are not a second copy"
        );
        let n = intake_trace::HOURS;
        assert_eq!(
            v["page"][0]["parts"][0]["rows"].as_array().map(Vec::len),
            Some(n)
        );
    }

    #[test]
    fn the_window_is_clamped_and_blank_is_the_default() {
        let q = |d: &str| days(&HashMap::from([("itdays".to_string(), d.to_string())]));
        assert_eq!(days(&HashMap::new()), DAYS_DEFAULT);
        assert_eq!(q(""), DAYS_DEFAULT);
        assert_eq!(q("0"), 1);
        assert_eq!(q("99"), DAYS_MAX);
        assert_eq!(q("x"), DAYS_DEFAULT);
    }

    #[test]
    fn the_refused_line_leads_and_a_search_finds_it_by_its_reason() {
        let g = gathered();
        let v = shown(&g, &HashMap::new());
        assert_eq!(v["rows"][0]["state"], "refused");
        assert_eq!(v["rows"][0]["steps"][0]["tone"], "bad");
        assert_eq!(v["table"]["total"], 2);
        let v = shown(
            &g,
            &HashMap::from([("itq".to_string(), "daily".to_string())]),
        );
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(
            v["rows"][0]["stopped"]["text"]
                .as_str()
                .map(|s| s.contains("10 new")),
            Some(true)
        );
    }
}
