//! Log Day's "Sessions with a time record": the day-log record's bench sessions
//! (`hub_core::log_bench`) as a table on the shared table, under the view keys `b`. The
//! record is kept per day and outdated by a `log` event, so a keystroke in the search re-reads
//! nothing.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::boards;
use hub_core::log_bench::{self, BenchSession};
use hub_core::table::{self, Keys};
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

/// The page of sessions the view keeps, one page at `layout::page_rows("bench")`.
fn shown(ss: &[BenchSession], k: Keys) -> Value {
    let (mut rows, mut t) = k.view::<BenchSession>().summary(ss);
    table::page(
        &mut rows,
        &mut t,
        k.page(),
        hub_core::layout::page_rows("bench"),
    );
    json!({ "rows": rows, "table": t })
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
    Ok(Json(shown(&ss, Keys::of(&q, "b"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(what: &str, phase: &str, reds: f64) -> BenchSession {
        BenchSession {
            name: what.into(),
            phase: Some(phase.into()),
            ci_reds: Some(reds),
            ..Default::default()
        }
    }

    #[test]
    fn a_bench_query_returns_only_the_matching_sessions_and_a_summary() {
        let ss = [session("one", "1/2", 0.0), session("two", "2/2", 3.0)];
        let q: HashMap<String, String> = [("bq".to_string(), "two".to_string())].into();
        let v = shown(&ss, Keys::of(&q, "b"));
        assert_eq!(v["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(v["rows"][0]["name"], "two");
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(v["table"]["shown"], 1);
        let q: HashMap<String, String> = [("bs".to_string(), "red".to_string())].into();
        assert_eq!(shown(&ss, Keys::of(&q, "b"))["rows"][0]["name"], "two");
    }
}
