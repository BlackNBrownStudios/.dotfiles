//! Log Day's "Sessions with a time record": the day-log record's bench sessions
//! (`hub_core::log_bench`), as the section it describes, under the view keys `b`. The
//! record is kept per day and outdated by a `log` event, so a keystroke in the search re-reads
//! nothing.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::boards;
use hub_core::log_bench::{self, BenchSession};
use hub_core::table::Keys;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::cache::EventCache;
use crate::{bad, ApiResult, Shared};

/// The event kind that means a day-log record was written.
const KINDS: [&str; 1] = ["log"];
/// The backstop for a read no event outdated, should the watcher be down.
const READ_FOR_SECS: u64 = 30; // mechanism: a backstop for a missed event; the events drop it

/// A day's sessions, costliest first; the key is the day asked for, blank for the latest.
pub struct Cache(EventCache<Vec<BenchSession>, READ_FOR_SECS, String>);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Cache(EventCache::new(events, &KINDS, "log-bench"))
    }

    async fn sessions(&self, day: &str) -> Arc<Vec<BenchSession>> {
        let d = day.to_string();
        self.0
            .get(day.to_string(), move || {
                let day = (!d.is_empty()).then_some(d.as_str());
                boards::record(&boards::daylog_dir(), day)
                    .map(|r| log_bench::sessions(&r))
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default()
    }
}

/// The page of sessions the view keeps, as the section `log_bench` describes.
fn shown(ss: &[BenchSession], q: &HashMap<String, String>) -> Value {
    let (rows, table) = Keys::of(q, "b").cut(ss, hub_core::layout::page_rows("bench"));
    let rows: Vec<&BenchSession> = rows.iter().collect();
    json!({
        "page": [log_bench::section(&rows, Some(table.clone()))],
        "table": table,
    })
}

pub async fn get(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let day = q.get("date").map(String::as_str).unwrap_or("");
    if !day.is_empty() && !boards::is_day(day) {
        return Err(bad(StatusCode::BAD_REQUEST, "date is YYYY-MM-DD"));
    }
    let ss = s.bench.sessions(day).await;
    Ok(Json(shown(&ss, &q)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(what: &str, phase: &str, reds: f64) -> BenchSession {
        BenchSession {
            name: hub_core::display::Shown::name(what),
            phase: Some(phase.into()),
            ci_reds: Some(reds),
            ..Default::default()
        }
    }

    #[test]
    fn a_bench_query_returns_only_the_matching_sessions_and_a_summary() {
        let ss = [session("one", "1/2", 0.0), session("two", "2/2", 3.0)];
        for (k, v) in [("bq", "two"), ("bs", "red")] {
            let v = shown(&ss, &[(k.to_string(), v.to_string())].into());
            let rows = v["page"][0]["parts"][0]["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 1, "{k}");
            assert_eq!(rows[0]["cells"][0]["v"], "two");
            assert_eq!(
                (&v["table"]["total"], &v["table"]["shown"]),
                (&json!(2), &json!(1))
            );
        }
    }
}
