//! Flow's dispatch link block "Dispatch now" (`GET /api/dispatch/now`, `hub_core::dispatch_now`):
//! the last pass, the limits it judged, the queue's counts and the projects dispatch leaves
//! waiting. It starts no CLI of its own: the limits ride the header's cached read of the last
//! pass's `headroom.json` (`sessions::Cache::capacity`), the counts the queue's cached read, the
//! projects the settings page's cached read, and the pass is the tail of two small logs. The page
//! asks for it only while the dispatch link shows (dashboards rule 10).

use axum::extract::State;
use axum::routing::get as read;
use axum::{Json, Router};
use hub_core::dispatch_now::{self, DispatchNow};
use serde_json::Value;

use crate::cache::off;
use crate::{ApiResult, Shared};

/// The block's one route.
pub fn routes() -> Router<Shared> {
    Router::new().route("/api/dispatch/now", read(get))
}

/// Why the headroom file is not there, in the header read's own words.
fn headroom_error(errors: &[String]) -> String {
    errors
        .iter()
        .find(|e| e.starts_with("headroom.json: "))
        .cloned()
        .unwrap_or_else(|| "headroom.json: not read".into())
}

pub async fn get(State(s): State<Shared>) -> ApiResult<Json<DispatchNow>> {
    let (cap, queue, page, pass) = tokio::join!(
        s.session_table.capacity(),
        s.queue.queue(),
        crate::settings::read(),
        off(|| dispatch_now::read_pass(&dispatch_now::state_dir())),
    );
    let pass = pass.and_then(|r| r).map_err(|e| format!("last pass: {e}"));
    // Each source fails on its own: a failed capacity read is the limits' error alone.
    let cap = cap.map_err(|e| format!("capacity: {e}"));
    let headroom: Result<&Value, String> = match &cap {
        Ok(c) => c.headroom.as_ref().ok_or_else(|| headroom_error(&c.errors)),
        Err(e) => Err(e.clone()),
    };
    let queue_read = if queue.stats.is_none() && !queue.errors.is_empty() {
        Err(queue.errors.join("; "))
    } else {
        Ok(&queue)
    };
    // The projects come from the same page the switch table below it draws.
    let rows = match &page {
        Ok(p) => match p.error.as_ref().or(p.projects.error.as_ref()) {
            Some(e) => Err(e.clone()),
            None => Ok(p.projects.rows.as_slice()),
        },
        Err(e) => Err(format!("projects: {e}")),
    };
    Ok(Json(dispatch_now::build(pass, headroom, queue_read, rows)))
}
