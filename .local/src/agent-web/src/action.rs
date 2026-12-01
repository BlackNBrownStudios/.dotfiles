//! `POST /api/action/{name}`: the one route over `hub_core::action_table`. The table owns each
//! action's params, confirm and command, so this route only names the row, hands it the
//! request's params and answers with what it printed; an unknown name or a refused param is a 400
//! and writes nothing.

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::action_table::{self, Args, Ctx};
use hub_core::session_actions::System;
use serde::Deserialize;

use crate::{bad, ApiResult, Shared};

/// The params are the row's own, flat beside `confirm`; the table refuses one it does not declare.
#[derive(Deserialize)]
pub struct Body {
    #[serde(default)]
    confirm: bool,
    #[serde(flatten)]
    params: Args,
}

/// The routes; `main.rs` merges them, and `audit::ROUTES` names the write.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/action", get(list))
        .route("/api/action/{name}", post(run))
}

/// The table as a page draws it: each row's name, words, confirm, record and params, so a
/// button and its prompt say what the table says and the page keeps no copy of them.
async fn list() -> Json<serde_json::Value> {
    Json(serde_json::Value::Array(
        action_table::table().iter().map(described).collect(),
    ))
}

fn described(d: &action_table::Def) -> serde_json::Value {
    let lower = |s: String| s.to_lowercase();
    serde_json::json!({
        "name": d.name,
        "label": d.label,
        "describe": d.describe,
        "danger": d.danger,
        "confirm": lower(format!("{:?}", d.confirm)),
        "on": lower(format!("{:?}", d.on)),
        "params": d.params.iter().map(|p| serde_json::json!({
            "name": p.name,
            "kind": lower(format!("{:?}", p.kind)),
            "required": p.required,
        })).collect::<Vec<_>>(),
    })
}

async fn run(
    State(s): State<Shared>,
    UrlPath(name): UrlPath<String>,
    Json(b): Json<Body>,
) -> ApiResult<Json<serde_json::Value>> {
    let def = action_table::find(&name)
        .ok_or_else(|| bad(StatusCode::BAD_REQUEST, format!("no action {name}")))?;
    let out = tokio::task::spawn_blocking(move || {
        action_table::run(&def, &b.params, b.confirm, &Ctx::new(&System)).map(|o| (def.name, o))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::BAD_REQUEST, e))?;
    // An action can change a queue item, and the sidebar joins the Queue cache's items.
    s.queue.clear();
    Ok(Json(
        serde_json::json!({ "action": out.0, "output": out.1 }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_is_the_confirm_and_the_rows_own_params() {
        let b: Body =
            serde_json::from_str(r#"{"confirm":true,"target":"lab/x:1","account":"bnb"}"#).unwrap();
        assert!(b.confirm);
        assert_eq!(b.params.len(), 2);
        let b: Body = serde_json::from_str(r#"{"target":"lab/x:1"}"#).unwrap();
        assert!(!b.confirm, "no confirm is not a confirm");
        assert!(serde_json::from_str::<Body>(r#"{"confirm":"yes"}"#).is_err());
    }

    #[test]
    fn a_row_is_described_in_the_words_the_page_keys_on() {
        let d = described(&action_table::find("focus-move").unwrap());
        assert_eq!(d["on"], "focus");
        assert_eq!(d["confirm"], "once");
        let kinds: Vec<_> = d["params"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["name"].as_str().unwrap(), p["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("target", "line"),
                ("to", "word"),
                ("tag", "word"),
                ("untag", "flag")
            ]
        );
        assert_eq!(
            described(&action_table::find("inbox-capture").unwrap())["on"],
            "daily"
        );
    }

    #[test]
    fn an_unknown_name_is_no_row() {
        assert!(action_table::find("rm-rf").is_none());
    }
}
