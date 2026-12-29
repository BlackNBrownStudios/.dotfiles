//! Flow's tables on Stats. The lanes: `GET /api/flow/lanes`, each live item's time in each
//! in-flight step over the last 24h (`hub_core::flow::lanes`), longest in its current step first,
//! on the shared table under the `l` view keys (table.js `pre`). The stages: `GET /api/flow/stats`,
//! one row per main state (`hub_core::flow::stats`) under the `f` view keys.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::flow::lanes::{self, Lanes};
use hub_core::flow::StageRow;
use hub_core::table::Keys;
use serde_json::{json, Value};

use crate::{bad, ApiResult, Shared};

/// Flow's reads: the rail, its lanes and its stages, and Factory's definitions (`crate::factory`).
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/flow", get(crate::tasks::rail))
        .route("/api/flow/lanes", get(get_lanes))
        .route("/api/flow/stats", get(get_stats))
        .route("/api/factory", get(crate::factory::get))
}

/// The view keys' prefixes, the same in the URL and in queue.js.
const PRE: &str = "l";
const STATS_PRE: &str = "f";

async fn get_stats(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let stages = hub_core::stage_switch::Stages::read();
        let rows = hub_core::pipeline::read().map(|p| hub_core::flow::stats(p.as_ref(), &stages));
        stats_shown(rows, &q)
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The stages' rows the view keeps; with the snapshot unread or absent, no rows and why, never a
/// table of blanks that reads as a quiet flow.
fn stats_shown(rows: Result<Option<Vec<StageRow>>, String>, q: &HashMap<String, String>) -> Value {
    let k = Keys::of(q, STATS_PRE);
    let per = hub_core::layout::page_rows("stats");
    let why = match rows {
        Ok(Some(rows)) => {
            let (rows, table) = k.cut(&rows, per);
            return json!({ "rows": rows, "error": null, "table": table });
        }
        Ok(None) => "no snapshot yet".to_string(),
        Err(e) => e,
    };
    let (_, table) = k.cut::<StageRow>(&[], per);
    json!({ "rows": [], "error": why, "table": table })
}

async fn get_lanes(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let queue = s.queue.queue().await;
    tokio::task::spawn_blocking(move || {
        let (l, err) = joined(&queue, hub_core::pipeline::read());
        shown(l, err, &q)
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The lanes of the live queue and the record, or why there are none: an unread queue lists no
/// items, which is an error, never a table of nothing live.
fn joined(
    queue: &hub_core::queue::Queue,
    p: Result<Option<hub_core::pipeline::Pipeline>, String>,
) -> (Option<Lanes>, Option<String>) {
    if !queue.errors.is_empty() {
        return (
            None,
            Some(hub_core::display::Shown::joined(&queue.errors, "; ")),
        );
    }
    match p {
        Ok(p) => (lanes::lanes(Some(queue), p.as_ref()), None),
        Err(e) => (None, Some(e)),
    }
}

/// The page of rows the view keeps, with the stage columns' labels; with the record unread, no rows
/// and why, never an empty table that reads as nothing live.
fn shown(l: Option<Lanes>, err: Option<String>, q: &HashMap<String, String>) -> Value {
    let k = Keys::of(q, PRE);
    let Some(l) = l else {
        let (_, table) = k.cut::<lanes::LaneRow>(&[], hub_core::layout::page_rows("lanes"));
        let why = err.unwrap_or_else(|| "the snapshot has no lanes yet".into());
        return json!({ "rows": [], "cols": [], "error": why, "table": table });
    };
    let (rows, table) = k.cut(&l.rows, hub_core::layout::page_rows("lanes"));
    json!({ "rows": rows, "cols": l.cols, "as_of": l.as_of, "unrecorded": l.unrecorded, "newer": l.newer, "error": null, "table": table })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::flow::lanes::LaneRow;

    fn row(slug: &str, project: &str, here_min: i64) -> LaneRow {
        LaneRow {
            slug: slug.into(),
            project: project.into(),
            here_min,
            min: vec![0, here_min, 0, 0],
            ..LaneRow::default()
        }
    }

    #[test]
    fn the_lanes_view_filters_by_project_and_an_unread_record_says_why() {
        let l = Lanes {
            cols: vec![hub_core::display::Shown::chip("up next")],
            rows: vec![row("a", "agent-runtime", 90), row("b", "binks", 30)],
            ..Lanes::default()
        };
        let q = HashMap::from([("lq".to_string(), "project:binks".to_string())]);
        let v = shown(Some(l), None, &q);
        let slugs: Vec<&str> = (v["rows"].as_array().unwrap().iter())
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["b"]);
        // NEGATIVE CONTROL: an unread record is an error, not zero rows that read as all clear.
        let v = shown(
            None,
            Some("snapshot cannot be read".into()),
            &HashMap::new(),
        );
        assert_eq!(v["error"], "snapshot cannot be read");
        // NEGATIVE CONTROL: an unread queue is an error too, though the record was read.
        let q = hub_core::queue::Queue {
            errors: vec![hub_core::display::Shown::note("queue unreadable")],
            ..Default::default()
        };
        let (l, err) = joined(&q, Ok(Some(hub_core::pipeline::Pipeline::default())));
        assert_eq!((l, err.as_deref()), (None, Some("queue unreadable")));
    }

    #[test]
    fn the_stages_view_sorts_on_the_number_and_an_unread_snapshot_says_why() {
        let row = |key: &str, in_24h| StageRow {
            key: key.into(),
            in_24h: Some(in_24h),
            ..StageRow::default()
        };
        let rows = vec![row("queued", 3), row("running", 40), row("review", 12)];
        let q = HashMap::from([
            ("fsort".to_string(), "in".to_string()),
            ("fdir".to_string(), "desc".to_string()),
        ]);
        let v = stats_shown(Ok(Some(rows)), &q);
        let keys: Vec<&str> = (v["rows"].as_array().unwrap().iter())
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["running", "review", "queued"]);
        assert_eq!(v["error"], Value::Null);
        // NEGATIVE CONTROL: no snapshot, or one that cannot be read, is an error, not zero rows.
        let v = stats_shown(Ok(None), &HashMap::new());
        assert_eq!(
            (v["rows"].as_array().unwrap().len(), &v["error"]),
            (0, &json!("no snapshot yet"))
        );
        let v = stats_shown(Err("snapshot cannot be read".into()), &HashMap::new());
        assert_eq!(v["error"], "snapshot cannot be read");
    }
}
