//! `POST /api/action/{name}`: the one route over `hub_core::action_table`. The table owns each
//! action's params, confirm and command, so this route only names the row, hands it the
//! request's params and answers with what it printed; an unknown name or a refused param is a 400
//! and writes nothing. `GET /api/action` is the table as the page's buttons read it
//! (`static/actbar.js`).

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::action_table::{self, Args, Ctx, Shown};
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

/// The routes; `main.rs` merges them, and `audit::ROUTES` names the POST.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/action", get(rows))
        .route("/api/action/{name}", post(run))
}

/// Every row's name, words, confirm, record and params: what a button draws.
async fn rows() -> Json<Vec<Shown>> {
    Json(action_table::shown())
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
    // An action can change a queue item, and the sidebar joins the Queue cache's items; a reload
    // re-arms a timer the Sessions header reads.
    s.queue.clear();
    s.session_table.clear_capacity();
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
    fn an_unknown_name_is_no_row() {
        assert!(action_table::find("rm-rf").is_none());
    }
}
