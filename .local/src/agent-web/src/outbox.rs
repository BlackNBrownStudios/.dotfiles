//! Daily's outbox (`#daily/outbox`): `GET /api/outbox` is `hub_core::outbox::read` (the hub TUI's reader), and
//! `PUT /api/outbox {base, text}` hands the page's text to `notes outbox put --base`, the one
//! writer. The CLI compares `base` with the file's hash under its lock, so a sweep that took
//! lines since the page last read comes back as 409 with the current doc for the page to merge.
//! `ReviewCache` keeps the read of Flow's inbox (`hub_core::intake_review`): every line waiting in
//! the outbox and the projects' inboxes, which the task list joins (`tasks::stage`, the inbox
//! stage). The read is kept in an event cache, so a keystroke in the search re-reads nothing.
//! The inbox rows' buttons are action-table rows (`POST /api/action/intake-*`, `outbox-move`, `outbox-drop`,
//! `inbox-drop`); this file writes nothing for them, and `wrote` (main.rs) drops the cache after one.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get as read;
use axum::{Json, Router};
use hub_core::intake_review::{self, Review};
use hub_core::outbox::{self, View};
use hub_core::session_actions::{argv, System};
use serde::Deserialize;
use std::time::Duration;
use tokio::sync::broadcast;

use crate::cache::{EventCache, Keep};
use crate::{bad, cli, ApiResult};

/// The kinds that move a waiting line or a switch: the outbox doc and the chain event log, and
/// a project's `#inbox/off`. triage.js TRIAGE.onEvent re-reads on the same kinds; change both together.
const REVIEW_KINDS: [&str; 2] = ["outbox", "settings"];
/// The backstop for a change no event names (a sweep's kept answers), should none arrive.
const REVIEW_FOR_SECS: u64 = 30; // mechanism: a backstop for a missed event; the events drop it
/// The review took 5.4 s at the median on razer: about four times that, under its TTL
/// (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const REVIEW_EVERY: Duration = Duration::from_secs(20);

/// The most text the page may save; the outbox holds asks waiting a sweep, not documents.
const MAX_TEXT: usize = 64 * 1024;

/// The outbox's routes: the doc and its save.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().route("/api/outbox", read(get).put(save))
}

/// Read each time, not kept: this is the editor's base (`outbox.js` `adopt`), and a kept doc older
/// than the page's own save would merge back as taking its lines. Two `notes` calls, tens of ms.
pub async fn get() -> ApiResult<Json<View>> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    tokio::task::spawn_blocking(move || outbox::read(&System, &today))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The last review read, outdated by `REVIEW_KINDS` and cleared after a write through this server.
pub struct ReviewCache(EventCache<Review, REVIEW_FOR_SECS>);

impl ReviewCache {
    /// Its read, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.0
    }

    pub fn new(events: broadcast::Receiver<String>) -> Self {
        ReviewCache(EventCache::new(events, &REVIEW_KINDS, "inbox").at_most_every(REVIEW_EVERY))
    }

    pub fn clear(&self) {
        self.0.clear();
    }

    /// The review every inbox view narrows. A failed read is shown and read again on the next
    /// request, never kept.
    pub async fn gathered(&self) -> std::sync::Arc<Review> {
        self.0
            .get_if((), || intake_review::read(&System), |r| r.errors.is_empty())
            .await
            .unwrap_or_else(|e| {
                std::sync::Arc::new(Review {
                    errors: vec![e],
                    ..Review::default()
                })
            })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    base: String,
    text: String,
}

pub async fn save(Json(b): Json<Body>) -> Response {
    let Some(t) = cli::plain_text(&b.text, MAX_TEXT) else {
        return bad(
            StatusCode::BAD_REQUEST,
            "the outbox takes plain lines, under 64 KB",
        )
        .into_response();
    };
    if !cli::is_base(&b.base) {
        return bad(
            StatusCode::BAD_REQUEST,
            "base is the hash the page last read",
        )
        .into_response();
    }
    let base = b.base;
    match tokio::task::spawn_blocking(move || {
        cli::put(
            &argv(&["notes", "outbox", "put", "--base", &base]),
            &t,
            outbox::parse_doc,
        )
    })
    .await
    {
        Ok(o) => cli::respond(o),
        Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
