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

/// A page is a `notes board` and an `agent-queue list` read (about 1 s): the cache keeps the last
/// key's page only, so reloads of one task share it for this long (a second task read evicts it),
/// and a queue or outbox event outdates it sooner.
// mechanism: one read shared by reloads, as long as the sprint page's; no operator choice
const PAGE_SECS: u64 = 15;
/// The longest key a row id or an item slug is: one past it is no record's name.
const KEY_MAX: usize = 200; // limit(size): longer than any id or slug; no work waits on it

/// Outdated by a queue or outbox event (watcher.rs), cleared by a write this server made.
pub static PAGE: ReadCache<TaskPage, PAGE_SECS, String> = ReadCache::new("task-page");

#[derive(Deserialize)]
struct Q {
    k: String,
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/task/page", get(page))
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
    use super::{key_ok, TaskPage, PAGE};

    #[tokio::test]
    async fn a_board_write_invalidates_the_task_read_even_when_the_command_fails() {
        let key = "test-board-write".to_string();
        let page = || async { Ok::<_, String>(TaskPage::default()) };
        PAGE.get(key.clone(), page()).await.unwrap();
        // The action handler clears Board after a command failure as well as after success.
        crate::board::clear();
        let (read, before_write) = crate::cache::stamped(PAGE.get(key, page())).await;
        read.unwrap();
        assert!(
            before_write,
            "the kept task page must refresh after a board write"
        );
    }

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
