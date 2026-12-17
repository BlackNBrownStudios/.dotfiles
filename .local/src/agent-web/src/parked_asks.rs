//! Home's Parked asks (`GET /api/asks/parked`): the asks parked until a date, soonest back first,
//! as a table on the shared table (`hub_core::parked_asks`, view keys under the `p` prefix:
//! `pq ps psort pdir ppg`). The read is the one `agent-ask list --parked`; a keystroke in the
//! search narrows what it returned, and a failed read is a 502 the page says, never an empty list.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use hub_core::boards::{self, Ask};
use hub_core::session_actions::System;
use hub_core::table::{self, Keys};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::cache::off;
use crate::{bad, ApiResult};

/// The view keys' prefix, the same in Home's URL (waiting.js `PARKED_PRE`) and here.
const PRE: &str = "p";

/// The page of parked asks the view keeps, soonest back first until a header says otherwise, and
/// the controls that drew it.
fn shown(mut asks: Vec<Ask>, q: &HashMap<String, String>) -> Value {
    asks.sort_by(|a, b| a.parked_until.cmp(&b.parked_until));
    let k = Keys::of(q, PRE);
    let (mut rows, mut t) = k.view::<Ask>().summary(&asks);
    table::page(
        &mut rows,
        &mut t,
        k.page(),
        hub_core::layout::page_rows("home/parked"),
    );
    json!({ "rows": rows, "table": t })
}

pub async fn get(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let asks = off(|| boards::ask_list(&System, boards::AskSet::Parked))
        .await
        .and_then(|r| r)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(shown(asks, &q)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str, project: &str, until: &str) -> Ask {
        Ask {
            id: id.into(),
            project: project.into(),
            parked_until: until.into(),
            question: hub_core::display::Shown::note(&format!("question {id}")),
            ..Ask::default()
        }
    }

    fn asks() -> Vec<Ask> {
        vec![
            ask("a", "dotfiles", "2026-12-09"),
            ask("b", "playground", "2026-12-03"),
            ask("c", "dotfiles", "2026-12-20"),
        ]
    }

    fn q(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_soonest_back_leads_and_a_summary_rides_with_the_rows() {
        let v = shown(asks(), &HashMap::new());
        let ids: Vec<_> = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].clone())
            .collect();
        assert_eq!(ids, ["b", "a", "c"]);
        assert_eq!(v["table"]["total"], 3);
    }

    #[test]
    fn a_pq_term_returns_only_the_matching_rows_and_a_table() {
        let v = shown(asks(), &q(&[("pq", "project:dotfiles")]));
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r["project"] == "dotfiles"));
        assert_eq!(
            (v["table"]["shown"].clone(), v["table"]["total"].clone()),
            (2.into(), 3.into())
        );
        // Another table's key under another prefix reads nothing of this one.
        assert_eq!(
            shown(asks(), &q(&[("q", "project:dotfiles")]))["table"]["shown"],
            3
        );
    }
}
