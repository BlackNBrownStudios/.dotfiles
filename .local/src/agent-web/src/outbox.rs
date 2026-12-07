//! Daily's outbox (`#daily/outbox`): `GET /api/outbox` is the outbox doc of `hub_core::outbox` (the hub TUI's reader), and
//! `PUT /api/outbox {base, text}` hands the page's text to `notes outbox put --base`, the one
//! writer. The CLI compares `base` with the file's hash under its lock, so a sweep that took
//! lines since the page last read comes back as 409 with the current doc for the page to merge.
//! `GET /api/outbox/handled` is the same page's "Handled today": what intake did with its lines today
//! (`hub_core::outbox::Step`), a table on the shared table under the `h` prefix, kept in an event
//! cache like the review's.
//! `GET /api/outbox/review` is Flow's inbox panel (`#flow/inbox`, `hub_core::intake_review`):
//! every line waiting in the outbox and the projects' inboxes, with its source, age, why held and
//! triage's kept answer, as a table on the shared table (`hub_core::table`, view keys under the
//! `i` prefix). The read is kept in an event cache, so a keystroke in the search re-reads nothing.
//! Its buttons are action-table rows (`POST /api/action/intake-*`, `outbox-move`, `outbox-drop`,
//! `inbox-drop`); this file writes nothing for them, and `wrote` (main.rs) drops the cache after one.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get as read;
use axum::{Json, Router};
use hub_core::intake_review::{self, Line, Review};
use hub_core::outbox::{self, Step};
use hub_core::session_actions::{argv, System};
use hub_core::table::{self, Keys};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio::sync::broadcast;

use crate::cache::EventCache;
use crate::{bad, cli, ApiResult, Shared};

/// The kinds that move a waiting line or a switch: the outbox doc and the chain event log, and
/// a project's `#inbox/off`. triage.js TRIAGE.onEvent re-reads on the same kinds; change both together.
const REVIEW_KINDS: [&str; 2] = ["outbox", "settings"];
/// The backstop for a change no event names (a sweep's kept answers), should none arrive.
const REVIEW_FOR_SECS: u64 = 30; // mechanism: a backstop for a missed event; the events drop it

/// The most text the page may save; the outbox holds asks waiting a sweep, not documents.
const MAX_TEXT: usize = 64 * 1024;

/// The outbox's routes: the doc and its save. Flow's inbox panel's read (`review`) needs the
/// shared state for its cache, so main.rs routes it.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().route("/api/outbox", read(get).put(save))
}

/// Read each time, not kept: this is the editor's base (`outbox.js` `adopt`), and a kept doc older
/// than the page's own save would merge back as taking its lines. Two `notes` calls, tens of ms.
/// The steps are `/api/outbox/handled`'s, so a save re-reads no log.
pub async fn get() -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(|| outbox::doc(&System))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(|doc| Json(json!({ "doc": doc })))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// Today's intake steps, newest first, kept per day and outdated by `REVIEW_KINDS`' `outbox`
/// (the chain event log is one of the files that kind names), so a keystroke in the search
/// re-reads nothing and the first read after midnight is the new day's.
pub struct StepsCache(EventCache<Vec<Step>, REVIEW_FOR_SECS, String>);

impl StepsCache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        StepsCache(EventCache::new(events, &REVIEW_KINDS, "outbox-steps"))
    }

    pub fn clear(&self) {
        self.0.clear();
    }

    pub async fn steps(&self) -> std::sync::Arc<Vec<Step>> {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.0
            .get(today.clone(), move || {
                outbox::steps(&outbox::log(&System, &today))
            })
            .await
            .unwrap_or_default()
    }
}

/// Handled today's page of rows with its summary: the chips count every step, and the view keeps
/// the rest.
fn handled_shown(steps: &[Step], k: Keys) -> Value {
    let (mut rows, mut t) = k.view::<Step>().summary(steps);
    table::page(
        &mut rows,
        &mut t,
        k.page(),
        hub_core::layout::page_rows("handled"),
    );
    json!({ "rows": rows, "table": t })
}

/// Handled today's view keys are under its `h` prefix (table.js), the same in the URL and here.
pub async fn handled(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let steps = s.steps.steps().await;
    Json(handled_shown(&steps, Keys::of(&q, "h")))
}

/// The last review read, outdated by `REVIEW_KINDS` and cleared after a write through this server.
pub struct ReviewCache(EventCache<Review, REVIEW_FOR_SECS>);

impl ReviewCache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        ReviewCache(EventCache::new(events, &REVIEW_KINDS, "inbox"))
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

/// The panel's head (runner, projects to move to, the inbox switches, errors), the page of rows
/// the view keeps with its summary, and `live`: every line's kept-answer hash, filtered or not,
/// which the page's approvals are pruned against.
fn shown(r: &Review, k: Keys) -> Value {
    let (mut rows, mut t) = k.view::<Line>().summary(&r.lines);
    table::page(
        &mut rows,
        &mut t,
        k.page(),
        hub_core::layout::page_rows("flow/inbox"),
    );
    let live: Vec<&str> = r
        .lines
        .iter()
        .filter(|l| !l.off)
        .filter_map(|l| l.hash.as_deref())
        .collect();
    json!({
        "rows": rows,
        "table": t,
        "live": live,
        "runner_on": r.runner_on,
        "projects": r.projects,
        "inboxes": r.inboxes,
        "errors": r.errors,
    })
}

/// The inbox table's view keys are under its `i` prefix (table.js), the same in the URL and here.
pub async fn review(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let r = s.inbox.gathered().await;
    Json(shown(&r, Keys::of(&q, "i")))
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

    fn line(from: &str, text: &str, hash: Option<&str>) -> Line {
        Line {
            from: from.into(),
            lane: (from != "outbox").then(|| "human".into()),
            raw: format!("- {text}"),
            text: text.into(),
            source: "human",
            since: None,
            held: None,
            hash: hash.map(Into::into),
            says: None,
            off: false,
        }
    }

    fn step(action: &str, to: &str, text: &str) -> Step {
        Step {
            ts: "2026-12-07T09:10:00-08:00".into(),
            action: action.into(),
            to: to.into(),
            text: text.into(),
            ..Step::default()
        }
    }

    #[test]
    fn handled_today_narrows_by_a_facet_and_a_chip_and_a_bare_word_finds_the_line() {
        let steps = vec![
            step("filed", "dotfiles", "fix the chip"),
            step("left", "", "tidy stuff"),
            step("filed", "game", "a game line"),
        ];
        let n = |q: &str, s: &str| {
            let v = handled_shown(
                &steps,
                Keys {
                    q,
                    s,
                    ..Keys::default()
                },
            );
            assert_eq!(v["table"]["total"], 3);
            v["rows"].as_array().unwrap().len()
        };
        assert_eq!(n("", ""), 3);
        assert_eq!(n("project:dotfiles", ""), 1);
        assert_eq!(n("", "filed"), 2);
        assert_eq!(n("", "left"), 1);
        assert_eq!(n("tidy", ""), 1, "a bare word finds a step by its line");
    }

    #[test]
    fn the_inbox_view_narrows_the_rows_and_keeps_every_live_hash() {
        let r = Review {
            lines: vec![
                line("outbox", "a capture", None),
                line("dotfiles", "fix the chip", Some("a1")),
                line("game", "a game line", Some("b2")),
            ],
            ..Review::default()
        };
        let v = shown(
            &r,
            Keys {
                q: "project:dotfiles",
                ..Keys::default()
            },
        );
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["from"], "dotfiles");
        assert_eq!(v["table"]["total"], 3);
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(
            v["live"],
            json!(["a1", "b2"]),
            "approvals prune against every line, not the page"
        );
    }
}
