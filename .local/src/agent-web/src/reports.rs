//! The Reports tab: what agents filed for the human, through `hub_core::reports` (the one reader;
//! the hub TUI's Reports tab draws the same view). `GET /api/reports` is the head (the day, the
//! moved line, the unread count) for the local day, and `GET /api/reports/today` and
//! `/api/reports/archive` are its two tables on the shared table (`hub_core::table`, view keys
//! under `t` and `a`), each a page of rows with its summary. `POST /api/reports/read {id}` marks
//! one report read through `notes report read`, the stamp's one writer, and answers with the head
//! as it is after. A report's body is the Daily
//! tab's reader (`/api/focus?t=<target>`), so this handler never touches the filesystem.

use std::collections::HashMap;

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::{get as read_route, post};
use axum::{Json, Router};
use hub_core::reports::{self, Read, Row};
use hub_core::session_actions::System;
use hub_core::table::{self, Keys};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::cache::{off, ReadCache};
use crate::{bad, ApiResult, Shared};

/// A read lists every report file; the badge's read on each page load, the open tab's tick and
/// each client share one for this long. A mark-read drops it, so the answer shows the stamp.
const CACHE_SECS: u64 = 60;
/// Kept by day, so the first read after midnight is the new day's view.
static READ: ReadCache<Read, CACHE_SECS, String> = ReadCache::new("reports");

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

async fn read_all() -> ApiResult<std::sync::Arc<Read>> {
    let day = today();
    let d = day.clone();
    let read = async move {
        off(move || reports::read_lists(&System, &d))
            .await
            .and_then(|r| r)
    };
    READ.get(day, read)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The tab's head: the day, the moved line and the unread count (the nav's badge). The tiles are
/// each table's own state tiles, and the rows its two routes.
fn head(r: &Read) -> Value {
    let v = &r.view;
    json!({ "today": v.today, "moved": v.moved, "unread": v.unread })
}

pub async fn get() -> ApiResult<Json<Value>> {
    Ok(Json(head(&*read_all().await?)))
}

/// One table's page of `rows` under its view keys: Today's are under `t`, Archive's under `a`
/// (static/table.js `pre`), paged by the section's `layout::page_rows`.
fn shown(rows: &[Row], k: Keys, section: &str) -> Value {
    let (mut page, mut t) = k.view::<Row>().summary(rows);
    table::page(
        &mut page,
        &mut t,
        k.page(),
        hub_core::layout::page_rows(section),
    );
    json!({ "rows": page, "table": t })
}

pub async fn today_list(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let r = read_all().await?;
    Ok(Json(shown(&r.lists.today, Keys::of(&q, "t"), "reports")))
}

pub async fn archive_list(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let r = read_all().await?;
    Ok(Json(shown(&r.lists.archive, Keys::of(&q, "a"), "archive")))
}

/// The tab's routes: the head, its two tables and the mark-read.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/reports", read_route(get))
        .route("/api/reports/today", read_route(today_list))
        .route("/api/reports/archive", read_route(archive_list))
        .route("/api/reports/read", post(read))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkRead {
    id: String,
}

pub async fn read(Json(r): Json<MarkRead>) -> ApiResult<Json<Value>> {
    // A bad id is refused here, before a thread or the CLI.
    reports::read_argv(&r.id).map_err(|m| bad(StatusCode::BAD_REQUEST, m))?;
    off(move || reports::mark_read(&System, &r.id))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map_err(|e| bad(StatusCode::CONFLICT, e))?;
    READ.clear();
    get().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_read_with_an_id_that_is_no_report_is_refused_before_the_cli() {
        for id in ["", "--all", "2026-11-24-../x", "2026-11-24-UPS", "x"] {
            let got = read(Json(MarkRead { id: id.into() })).await;
            assert_eq!(
                got.err().map(|e| e.0),
                Some(StatusCode::BAD_REQUEST),
                "{id}"
            );
        }
    }

    #[test]
    fn today_is_the_local_date() {
        let t = today();
        assert!(
            chrono::NaiveDate::parse_from_str(&t, "%Y-%m-%d").is_ok(),
            "{t}"
        );
    }

    /// The tab's two lists as the routes serve them: a query under the table's own prefix keeps
    /// only its rows beside a summary, and each list reads only its own keys.
    #[test]
    fn each_list_narrows_by_its_own_view_keys_and_carries_a_summary() {
        let line = |id: &str, date: &str, from: &str, stream: bool| {
            format!(
                r#"{{"id":"{id}","kind":"report","date":"{date}","slug":"x","title":"T {id}","summary":"s","from":"{from}","needs_you":false,"created":"{date}T10:00:00-08:00","updated":"","read":null,"stream":{stream},"target":"journal/refs/{date}/x"}}"#
            )
        };
        let out = [
            line("2026-11-24-a", "2026-11-24", "ar-1", true),
            line("2026-11-24-b", "2026-11-24", "ar-2", true),
            line("2026-11-23-c", "2026-11-23", "ar-1", false),
        ]
        .join("\n");
        let l = reports::lists(&reports::parse(&out).unwrap(), "2026-11-24");
        let q = |k: &str, v: &str| HashMap::from([(k.to_string(), v.to_string())]);
        let v = shown(&l.today, Keys::of(&q("tq", "from:ar-2"), "t"), "reports");
        assert_eq!(v["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(v["rows"][0]["id"], "2026-11-24-b");
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(v["table"]["shown"], 1);
        let v = shown(&l.archive, Keys::of(&q("tq", "from:ar-2"), "a"), "archive");
        assert_eq!(v["rows"][0]["id"], "2026-11-23-c");
        assert_eq!(v["table"]["total"], 1);
    }
}
