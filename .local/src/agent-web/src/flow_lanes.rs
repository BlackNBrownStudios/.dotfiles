//! Flow's tables on Stats, each sent as the `page` hub-core describes (queue.js draws it with
//! page.js). The lanes: `GET /api/flow/lanes`, each live item's time in each in-flight step over
//! the last 24h (`hub_core::flow::lanes`), longest in its current step first, under the `l` view
//! keys (table.js `pre`). The stages: `GET /api/flow/stats`, one row per main state
//! (`hub_core::flow::stats`) under the `f` view keys.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::flow::lanes;
use hub_core::flow::stats;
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

async fn get_stats(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let stages = hub_core::stage_switch::Stages::read();
        let rows = hub_core::pipeline::read().map(|p| hub_core::flow::stats(p.as_ref(), &stages));
        json!({ "page": [stats::stages(rows, &Keys::of(&q, stats::PRE), true)] })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn get_lanes(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let queue = s.queue.queue().await;
    tokio::task::spawn_blocking(move || {
        let p = hub_core::pipeline::read();
        let read = lanes::read(
            &queue,
            p.as_ref().map(Option::as_ref).map_err(String::as_str),
        );
        let now = chrono::Utc::now().timestamp();
        json!({ "page": [lanes::section(read, &Keys::of(&q, lanes::PRE), now, true)] })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::flow::lanes::{LaneRow, Lanes};
    use hub_core::flow::StageRow;
    use hub_core::pipeline::Pipeline;

    /// The page's one section as JSON, as queue.js reads it.
    fn page(s: hub_core::view::Section) -> Value {
        json!([s])
    }

    /// Each row's first cell, in the table of the page's one section (in its fold, if it folds).
    fn firsts(v: &Value) -> Vec<String> {
        let mut parts = v[0]["parts"].as_array().unwrap().clone();
        if parts[0]["kind"] == "fold" {
            parts = parts[0]["parts"].as_array().unwrap().clone();
        }
        let t = parts.iter().find(|p| p["kind"] == "table").unwrap();
        (t["rows"].as_array().unwrap().iter())
            .map(|r| r["cells"][0]["v"].as_str().unwrap().to_string())
            .collect()
    }

    fn row(slug: &str, project: &str, here_min: i64) -> LaneRow {
        LaneRow {
            slug: slug.into(),
            project: project.into(),
            here_min,
            min: vec![0, here_min, 0],
            ..LaneRow::default()
        }
    }

    #[test]
    fn the_lanes_view_filters_by_project_and_an_unread_queue_says_why() {
        let l = Lanes {
            cols: vec![hub_core::display::Shown::chip("up next")],
            rows: vec![row("a", "agent-runtime", 90), row("b", "binks", 30)],
            ..Lanes::default()
        };
        let q = HashMap::from([("lq".to_string(), "project:binks".to_string())]);
        let v = page(lanes::section(
            Ok(Some(l)),
            &Keys::of(&q, lanes::PRE),
            0,
            true,
        ));
        assert_eq!(firsts(&v), ["b"]);
        // NEGATIVE CONTROL: an unread queue is an error, though the record was read.
        let q = hub_core::queue::Queue {
            errors: vec![hub_core::display::Shown::note("queue unreadable")],
            ..Default::default()
        };
        let read = lanes::read(&q, Ok(Some(&Pipeline::default())));
        assert_eq!(read, Err("queue unreadable".to_string()));
    }

    #[test]
    fn the_stages_view_sorts_on_the_number() {
        let row = |key: &str, in_24h| StageRow {
            key: key.into(),
            label: hub_core::display::Shown::name(key),
            in_24h: Some(in_24h),
            ..StageRow::default()
        };
        let rows = vec![row("queued", 3), row("running", 40), row("review", 12)];
        let q = HashMap::from([
            ("fsort".to_string(), "in".to_string()),
            ("fdir".to_string(), "desc".to_string()),
        ]);
        let v = page(stats::stages(
            Ok(Some(rows)),
            &Keys::of(&q, stats::PRE),
            true,
        ));
        assert_eq!(firsts(&v), ["running", "review", "queued"]);
    }
}
