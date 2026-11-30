//! Set and end a setting's override from Costs > Limits. The page reads the settings with the rest
//! of Costs (`hub_core::costs`); these two routes are the writers, and each runs `settings` through
//! `hub_core::settings`, which checks the key against the registry and the value's type, bounds and
//! times before any argv is built. What the CLI says on a refusal is the 400's body.

use axum::http::StatusCode;
use axum::Json;
use hub_core::session_actions::System;
use hub_core::settings::{self, End, Set};

use crate::queue::act;
use crate::ApiResult;

/// A standing override or a window for a registry key.
pub async fn set(Json(b): Json<Set>) -> ApiResult<StatusCode> {
    let r = act(move || settings::set(&System, &b)).await;
    if r.is_ok() {
        crate::costs::outdate();
    }
    r
}

/// End a window (by its start) or the standing override.
pub async fn end(Json(b): Json<End>) -> ApiResult<StatusCode> {
    let r = act(move || settings::end(&System, &b)).await;
    if r.is_ok() {
        crate::costs::outdate();
    }
    r
}
