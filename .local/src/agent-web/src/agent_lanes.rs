//! Sessions > Lanes: `GET /api/lanes`, each harness and model's canary grade beside its real work
//! (`hub_core::agent_lanes`, the reader the hub TUI draws too), on the shared table under the `l`
//! view keys. Every cell is `Lane::cell` as served, so the page words no number itself, and a
//! lane's link to its sessions is `Lane::link` in the summary's `links`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::agent_lanes::{Lane, Lanes};
use hub_core::kept::Kept;
use hub_core::table::{Keys, Row};
use serde_json::{json, Value};

use crate::cache::{off, ReadCache};
use crate::{bad, ApiResult, Shared};

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/lanes", get(get_lanes))
}

/// The view keys' prefix; lanes.js `LANES_PRE` is written from it.
pub const LANES_PRE: &str = "l";

/// hub-core keeps a whole answer for `Lanes`' `Kept::KEEP_SECS` in a file, so most fills are a
/// file read, and `warm::kept` holds the last one across a restart; an answer missing a source is
/// shown and read again on the next request.
pub(crate) static LANES: ReadCache<Lanes, 60> = ReadCache::new("lanes");

/// The lanes, awaited in full when nothing is kept: two fleet-bench reads of seconds, which
/// `warm::rest` makes after a start.
pub(crate) async fn current() -> Result<Arc<Lanes>, String> {
    LANES
        .get_if((), off(hub_core::kept::read::<Lanes>), Lanes::whole)
        .await
}

async fn get_lanes(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let l = current()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(shown(&l, &q)))
}

/// Every lane the view keeps, each cell worded by hub-core, and what could not be read: a source
/// that failed is named in `errors`, so its columns of `-` never read as no canaries or no work.
fn shown(l: &Lanes, q: &HashMap<String, String>) -> Value {
    let (rows, table) = Keys::of(q, LANES_PRE).view::<Lane>().summary(&l.rows);
    let rows: Vec<Value> = rows
        .iter()
        .map(|r| {
            let cells: BTreeMap<&str, String> =
                Lane::COLUMNS.iter().map(|c| (*c, r.cell(c))).collect();
            json!({ "below": r.in_state("below"), "cells": cells })
        })
        .collect();
    json!({ "rows": rows, "table": table, "errors": l.errors, "work_days": l.work_days })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanes() -> Lanes {
        Lanes {
            at: 1,
            work_days: Some(7),
            rows: vec![
                Lane {
                    harness: "codex".into(),
                    model: "sol".into(),
                    effort: "high".into(),
                    runs: Some(162),
                    pass: Some(0.691),
                    vs_claude: "overlap".into(),
                    ..Lane::default()
                },
                Lane {
                    harness: "opencode".into(),
                    model: "glm".into(),
                    runs: Some(12),
                    pass: Some(0.1),
                    vs_claude: "below".into(),
                    items: Some(3),
                    ..Lane::default()
                },
            ],
            ..Lanes::default()
        }
    }

    fn view(pairs: &[(&str, &str)]) -> Value {
        let q = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        shown(&lanes(), &q)
    }

    #[test]
    fn a_lane_is_served_as_hub_core_words_it_with_the_link_to_its_sessions() {
        let v = view(&[]);
        for (i, l) in lanes().rows.iter().enumerate() {
            for c in Lane::COLUMNS {
                assert_eq!(v["rows"][i]["cells"][*c], l.cell(c), "{} {c}", l.name());
            }
        }
        // NEGATIVE CONTROL: a lane with no real work shows `-`, never 0.
        assert_eq!(v["rows"][0]["cells"]["items"], "-");
        assert_eq!(v["rows"][1]["cells"]["items"], "3");
        assert_eq!(
            v["table"]["links"][0]["model"],
            lanes().rows[0].link("model").unwrap().href()
        );
        assert_eq!(v["work_days"], 7);
    }

    #[test]
    fn the_view_reads_its_own_keys_and_each_kept_row_keeps_its_own_link() {
        let v = view(&[("ls", "below")]);
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&v["rows"][0]["cells"]["model"], &v["rows"][0]["below"]),
            (&json!("glm"), &json!(true))
        );
        assert_eq!(
            v["table"]["links"][0]["model"],
            lanes().rows[1].link("model").unwrap().href()
        );
        // NEGATIVE CONTROL: `s` and `q` are the Sessions table's keys, beside these in one URL.
        let v = view(&[("s", "below"), ("q", "harness:opencode")]);
        assert_eq!(v["rows"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_source_that_failed_is_named_beside_the_rows_of_the_other() {
        let mut l = lanes();
        l.errors = vec![hub_core::display::Shown::note("fleet-bench models: exit 1")];
        let v = shown(&l, &HashMap::new());
        assert_eq!(v["errors"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"].as_array().unwrap().len(), 2);
    }
}
