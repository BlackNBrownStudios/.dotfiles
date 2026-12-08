//! Flow's lanes table: `GET /api/flow/lanes`, each live item's time in each in-flight step over the
//! last 24h (`hub_core::flow::lanes`), longest in its current step first, on the shared table under
//! the `l` view keys (table.js `pre`).

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::flow::lanes::{self, Lanes};
use hub_core::table::Keys;
use serde_json::{json, Value};

use crate::{bad, ApiResult, Shared};

/// Flow's reads: the rail and its lanes.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/flow", get(crate::tasks::rail))
        .route("/api/flow/lanes", get(get_lanes))
}

/// The view keys' prefix, the same in the URL and in flow.js.
const PRE: &str = "l";

async fn get_lanes(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let queue = s.queue.queue().await;
    tokio::task::spawn_blocking(move || {
        let p = hub_core::pipeline::read();
        let l = lanes::lanes(Some(&queue), p.as_ref().ok().and_then(Option::as_ref));
        shown(l, p.err(), &q)
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The page of rows the view keeps, with the stage columns' labels; with the record unread, no rows
/// and why, never an empty table that reads as nothing live.
fn shown(l: Option<Lanes>, err: Option<String>, q: &HashMap<String, String>) -> Value {
    let k = Keys::of(q, PRE);
    let Some(l) = l else {
        let (_, table) = k.cut::<lanes::LaneRow>(&[], hub_core::layout::FOLD_ROWS);
        let why = err.unwrap_or_else(|| "the snapshot has no lanes yet".into());
        return json!({ "rows": [], "cols": [], "unrecorded": 0, "error": why, "table": table });
    };
    let (rows, table) = k.cut(&l.rows, hub_core::layout::FOLD_ROWS);
    json!({ "rows": rows, "cols": l.cols, "unrecorded": l.unrecorded, "error": null, "table": table })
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
            cols: vec!["up next".into()],
            rows: vec![row("a", "agent-runtime", 90), row("b", "binks", 30)],
            unrecorded: 0,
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
    }
}
