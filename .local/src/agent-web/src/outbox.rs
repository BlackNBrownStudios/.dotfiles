//! Daily's outbox (`#daily/outbox`): `GET /api/outbox` is `hub_core::outbox::read` (the hub TUI's reader), and
//! `PUT /api/outbox {base, text}` hands the page's text to `notes outbox put --base`, the one
//! writer. The CLI compares `base` with the file's hash under its lock, so a sweep that took
//! lines since the page last read comes back as 409 with the current doc for the page to merge.
//! `GET /api/outbox/review` is Flow's inbox panel (`#flow/inbox`, `hub_core::intake_review`):
//! every line waiting in the outbox and the projects' inboxes, with its source, age, why held and
//! triage's kept answer. Its buttons are action-table rows (`POST /api/action/intake-*`,
//! `outbox-move`, `outbox-drop`, `inbox-drop`); this file writes nothing for them. Its read runs
//! five CLIs (seconds on the fleet holder), so it is kept (`Review`): the panel is answered from
//! memory and reads again on the `ready` event once a refresh behind it lands.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get as read;
use axum::{Json, Router};
use hub_core::intake_review;
use hub_core::outbox::{self, View};
use hub_core::session_actions::{argv, System};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::cache::EventCache;
use crate::{bad, cli, ApiResult, Shared};

/// The most text the page may save; the outbox holds asks waiting a sweep, not documents.
const MAX_TEXT: usize = 64 * 1024;

/// The kinds that move a line or a switch the review shows, the ones the panel reads again on
/// (`static/triage.js`): the outbox doc and intake's event log (`outbox`), a project's inbox
/// switch (`settings`).
const REVIEW_KINDS: [&str; 2] = ["outbox", "settings"];
/// A project's `## Inbox` line, the triager's kept answers and the runner's switch change with
/// no event, so the review is not kept past this.
const REVIEW_SECS: u64 = 60; // mechanism: a staleness backstop, as intake.rs READ_FOR_SECS

/// Flow's inbox panel's read, kept until an event or `REVIEW_SECS` outdates it. A write through
/// this server (an action row, a switch, an outbox save) clears it (`wrote`).
pub struct Review(EventCache<intake_review::Review, REVIEW_SECS>);

impl Review {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Review(EventCache::new(events, &REVIEW_KINDS, "outbox-review"))
    }

    /// The kept review. One with a part that could not be read is shown, then read again on the
    /// next request, never kept; a read that panicked is a review with only that error.
    pub async fn read(&self) -> Arc<intake_review::Review> {
        self.0
            .get_if((), || intake_review::read(&System), |r| r.errors.is_empty())
            .await
            .unwrap_or_else(|e| {
                Arc::new(intake_review::Review {
                    errors: vec![e],
                    ..Default::default()
                })
            })
    }

    /// Drop the kept review, so the panel shows the write it just made.
    pub fn clear(&self) {
        self.0.clear();
    }
}

/// The outbox's routes: the doc and its save, and Flow's inbox panel's read.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/outbox", read(get).put(save))
        .route("/api/outbox/review", read(review))
}

pub async fn get() -> ApiResult<Json<View>> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    tokio::task::spawn_blocking(move || outbox::read(&System, &today))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

pub async fn review(State(s): State<Shared>) -> Json<intake_review::Review> {
    Json((*s.review.read().await).clone())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The kept review goes stale on exactly the kinds the panel reads again on, so neither shows
    /// a line the other has not seen (`resync` outdates every cache by itself).
    #[test]
    fn the_review_goes_stale_on_the_kinds_the_panel_reads_again_on() {
        let js = include_str!("../static/triage.js");
        let on = js
            .lines()
            .find(|l| l.contains("ev.kind !=="))
            .expect("triage.js onEvent names its kinds");
        let named: std::collections::BTreeSet<&str> = on
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|k| *k != "resync")
            .collect();
        assert_eq!(named, REVIEW_KINDS.into_iter().collect());
    }
}
