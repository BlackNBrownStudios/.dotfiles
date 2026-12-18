//! Flow's dispatch link block "Dispatch now" (`GET /api/dispatch/now`, `hub_core::dispatch_now`):
//! the lease holder's last pass, the limits it judged, the queue's counts and the projects dispatch leaves
//! waiting. It starts no CLI of its own: the limits ride the header's cached read of the last
//! pass's `headroom.json` (`sessions::Cache::capacity`), the counts the queue's cached read, the
//! projects the settings page's cached read, and the pass is `pass_health`'s read of the synced
//! `pass-steps.jsonl`, the same on every machine. The page asks for it only while the dispatch
//! link shows (dashboards rule 10).

use axum::extract::State;
use axum::Json;
use hub_core::dispatch_now::{self, DispatchNow};
use hub_core::pass_health;
use serde_json::Value;

use crate::cache::off;
use crate::{ApiResult, Shared};

/// Why the headroom file is not there, in the header read's own words.
fn headroom_error(errors: &[hub_core::display::Shown]) -> String {
    errors
        .iter()
        .map(hub_core::display::Shown::full)
        .find(|e| e.starts_with("headroom.json: "))
        .map(String::from)
        .unwrap_or_else(|| "headroom.json: not read".into())
}

pub async fn get(State(s): State<Shared>) -> ApiResult<Json<DispatchNow>> {
    let (cap, queue, page, pass) = tokio::join!(
        s.session_table.capacity(),
        s.queue.queue(),
        crate::settings::read(),
        off(|| pass_health::read(&pass_health::path(), chrono::Utc::now().timestamp())),
    );
    let pass = pass.and_then(|r| r).map_err(|e| format!("last pass: {e}"));
    // Each source fails on its own: a failed capacity read is the limits' error alone.
    let cap = cap.map_err(|e| format!("capacity: {e}"));
    let headroom: Result<&Value, String> = match &cap {
        Ok(c) => c.headroom.as_ref().ok_or_else(|| headroom_error(&c.errors)),
        Err(e) => Err(e.clone()),
    };
    let queue_read = if queue.stats.is_none() && !queue.errors.is_empty() {
        Err(hub_core::display::Shown::joined(&queue.errors, "; "))
    } else {
        Ok(&queue)
    };
    // The projects come from the same page the switch table below it draws.
    let rows = match &page {
        Ok(p) => match p.error.as_ref().or(p.projects.error.as_ref()) {
            Some(e) => Err(e.full().to_string()),
            None => Ok(p.projects.rows.as_slice()),
        },
        Err(e) => Err(format!("projects: {e}")),
    };
    Ok(Json(dispatch_now::build(pass, headroom, queue_read, rows)))
}
