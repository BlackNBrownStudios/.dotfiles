//! The Scorecard tab: `GET /api/scorecard`, the page hub-core describes (`hub_core::scorecard`,
//! the one the hub TUI draws and `hub scorecard --md` prints for the briefing), so the page only
//! draws. The lanes come from Sessions > Lanes' read (`agent_lanes::current`), never a second one.

use std::sync::Arc;

use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use hub_core::agent_lanes::Lanes;
use hub_core::display::Shown;
use hub_core::scorecard::{self, Scorecard};
use hub_core::session_actions::System;
use hub_core::view::Section;
use serde::Serialize;

use crate::agent_lanes;
use crate::cache::{failed, off, ReadCache};
use crate::Shared;

/// Two fleet-bench reads (about 1 s cold, 2026-12-30) and one Prometheus query over counts that
/// move by the hour: tabs and reloads share one read for this long, the hub TUI's
/// `SCORECARD_REFRESH`.
// mechanism: one read shared by tabs and reloads, as long as the TUI's refresh; no operator choice
const SCORECARD_SECS: u64 = 300;

pub(crate) static READ: ReadCache<Scorecard, SCORECARD_SECS> = ReadCache::new("scorecard");

/// The page and when it was read; the errors are each section's own "unread" head.
#[derive(Serialize)]
struct Answer {
    at: i64,
    page: Vec<Section>,
}

/// The shared read, which `warm::rest` makes after a start.
pub(crate) async fn current() -> Result<Arc<Scorecard>, String> {
    // A failed lanes read is the Models section's "unread", never an empty table.
    let lanes = agent_lanes::current().await.map_or_else(
        |e| Lanes {
            errors: vec![Shown::note(&format!("lanes: {e}"))],
            ..Lanes::default()
        },
        |l| (*l).clone(),
    );
    // A read with a source unread is answered but not kept, so the next request reads again
    // rather than showing "unread" for the whole TTL after the source is back.
    READ.get_if(
        (),
        off(move || {
            scorecard::of(
                &System,
                hub_core::vitals::bench(),
                lanes,
                chrono::Utc::now().timestamp(),
            )
        }),
        |c: &Scorecard| c.errors().is_empty(),
    )
    .await
}

fn render(c: &Scorecard) -> String {
    let out = Answer {
        at: c.at,
        page: scorecard::page(c),
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["page"], e.to_string()))
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/scorecard", get(answer))
}

async fn answer() -> Response {
    let body = current()
        .await
        .map_or_else(|e| failed(&["page"], e), |c| render(&c));
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}
