//! A task's page: `GET /api/task/page?k=<row id or item slug>`, the one read
//! `hub_core::task_page::read` makes of a board row, the queue items that worked it, their
//! sessions, cost, PRs and how it closed. `static/task.js` draws it at `#projects/rows/<id>`
//! (`hub_core::links` Kind::Row); its transcripts, screens and CI logs are read only when the
//! reader opens one, through the routes that already serve them.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::session_actions::System;
use hub_core::task_page::{self, TaskPage};
use serde::Deserialize;

use crate::cache::{off, ReadCache};
use crate::{bad, ApiResult, Shared};

/// A page is a `notes board` and an `agent-queue list` read (about 1 s): reloads and a second tab
/// share one for this long, and a queue or outbox event outdates it sooner.
// mechanism: one read shared by reloads, as long as the sprint page's; no operator choice
const PAGE_SECS: u64 = 15;
/// The longest key a row id or an item slug is: one past it is no record's name.
const KEY_MAX: usize = 200;

static PAGE: ReadCache<TaskPage, PAGE_SECS, String> = ReadCache::new("task-page");

#[derive(Deserialize)]
struct Q {
    k: String,
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/task/page", get(page))
}

/// A queue or outbox change: the next request answers the kept page once more and reads it again.
pub fn outdate() {
    PAGE.outdate();
}

/// A write this server made (a row closed or reopened): the next request reads again.
pub fn clear() {
    PAGE.clear();
}

/// Whether `k` can name a row or an item: ids and slugs are letters, digits, `-`, `_`, `.`, `:`,
/// and never start with `-`, which a command would read as a flag.
fn key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= KEY_MAX
        && !k.starts_with('-')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

async fn page(Query(q): Query<Q>) -> ApiResult<Json<serde_json::Value>> {
    let key = q.k.trim().to_string();
    if !key_ok(&key) {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            format!("refusing key {key:?}"),
        ));
    }
    let k = key.clone();
    let read = off(move || task_page::read(&System, &k, chrono::Utc::now().timestamp()));
    // A page with a record unread is answered but not kept, so the next open reads it again.
    PAGE.get_if(key, read, |p: &TaskPage| p.errors.is_empty())
        .await
        .map(|p| Json(serde_json::json!(&*p)))
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[cfg(test)]
mod tests {
    use super::key_ok;

    #[test]
    fn a_key_is_a_row_id_or_a_slug_and_nothing_else() {
        for k in ["ar-12415", "ar-6518-p1", "hub:dotfiles", "fix_x.2"] {
            assert!(key_ok(k), "{k}");
        }
        for k in ["", "a b", "a/b", "a&q=x", "--flag", &"x".repeat(201)] {
            assert!(!key_ok(k), "{k}");
        }
    }
}
