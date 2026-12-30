//! The tab-open counter: one JSON line per tab or inner tab the page opens, appended to
//! `~/.local/state/agent-web/tab-hits.jsonl` beside `widget-hits.jsonl`, so the next cut of a tab
//! is counted, not taste. The page's `tabHit` (static/app.js) is the one caller; only a tab and
//! inner tab `hub_core::layout` names are kept, so a stray or hand-typed request writes nothing.
//! An automated browser sends none (`countOpen`, static/ui.js).
//! A GET, not a POST: an open changes no ledger, so it skips the audit log and the cache clear
//! every write takes (`audit::layer`, `main::wrote`). Since `hosts::same_origin` passes a GET,
//! the route keeps only a request the browser marks `Sec-Fetch-Site: same-origin`, so another
//! page's `<img>` or link (a sibling `*.<domain>` host carries the cookie) counts nothing.
//! README "Tab opens" reads it.

use std::path::{Path, PathBuf};

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::Router;
use hub_core::layout::web_tabs;
use serde::Deserialize;

use crate::Shared;

#[derive(Deserialize)]
pub struct Hit {
    tab: String,
    #[serde(default)]
    inner: String,
}

/// The counter's file.
fn counter_file() -> PathBuf {
    agent_core::paths::home_state("agent-web/tab-hits.jsonl")
}

/// True when `tab` is a layout tab and `inner` is empty or one of its inner tabs.
fn known(tab: &str, inner: &str) -> bool {
    web_tabs()
        .find(|t| t.id == tab)
        .is_some_and(|t| inner.is_empty() || t.inner.iter().any(|i| i.id == inner))
}

/// True when the browser says this server's own page sent the request: a cross-site or
/// sibling-host fetch reads `cross-site` or `same-site`, and a request with no header is no page's.
fn from_own_page(h: &HeaderMap) -> bool {
    h.get("sec-fetch-site").is_some_and(|v| v == "same-origin")
}

/// Appends one open of `tab` (and `inner`, empty for a tab with none) to `f`, stamped now.
fn record(f: &Path, tab: &str, inner: &str) -> std::io::Result<()> {
    let line = serde_json::json!({ "at": agent_core::now_secs(), "tab": tab, "inner": inner });
    crate::widget::append(f, &line)
}

/// The counter's one route, merged into the signed-in API.
pub fn routes() -> Router<Shared> {
    Router::new().route("/api/tab-hit", get(hit))
}

/// `GET /api/tab-hit?tab=<id>&inner=<id>`: 204 once the line is handed to the writer, 400 for a
/// tab or inner tab the layout does not name, 403 for a request no page of this server sent.
async fn hit(headers: HeaderMap, Query(h): Query<Hit>) -> StatusCode {
    if !from_own_page(&headers) {
        return StatusCode::FORBIDDEN;
    }
    if !known(&h.tab, &h.inner) {
        return StatusCode::BAD_REQUEST;
    }
    tokio::task::spawn_blocking(move || {
        let f = counter_file();
        if let Err(e) = record(&f, &h.tab, &h.inner) {
            eprintln!("agent-web: tab hit not recorded: {}: {e}", f.display());
        }
    });
    StatusCode::NO_CONTENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_from_this_servers_own_page_counts() {
        let with = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert("sec-fetch-site", v.parse().unwrap());
            h
        };
        assert!(from_own_page(&with("same-origin")));
        // Negative controls: a sibling host, another site, a typed URL, and no header at all.
        assert!(!from_own_page(&with("same-site")));
        assert!(!from_own_page(&with("cross-site")));
        assert!(!from_own_page(&with("none")));
        assert!(!from_own_page(&HeaderMap::new()));
    }

    #[test]
    fn only_a_layout_tab_and_its_own_inner_tabs_are_kept() {
        let with_inner = web_tabs().find(|t| !t.inner.is_empty()).unwrap();
        let other = web_tabs().find(|t| t.inner.is_empty()).unwrap();
        assert!(known(with_inner.id, ""));
        assert!(known(with_inner.id, with_inner.inner[0].id));
        assert!(known(other.id, ""));
        assert!(known("agents", "") && known("ops", ""));
        assert!(!known("agents", "stats") && !known("ops", "providers"));
        // Negative controls: an unknown tab, an inner tab of no tab, another tab's inner tab.
        assert!(!known("nope", ""));
        assert!(!known(with_inner.id, "nope"));
        assert!(!known(other.id, with_inner.inner[0].id));
    }

    #[test]
    fn the_counter_sits_beside_the_widget_hits() {
        assert!(counter_file().ends_with(".local/state/agent-web/tab-hits.jsonl"));
    }

    #[test]
    fn each_open_appends_one_line_with_its_tab_and_inner_tab() {
        let dir = std::env::temp_dir().join(format!("agent-web-tab-hits-{}", std::process::id()));
        let f = dir.join("state/tab-hits.jsonl");
        record(&f, "costs", "").unwrap();
        record(&f, "reports", "archive").unwrap();
        let lines: Vec<serde_json::Value> = std::fs::read_to_string(&f)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            (lines[0]["tab"].as_str(), lines[0]["inner"].as_str()),
            (Some("costs"), Some(""))
        );
        assert_eq!(lines[1]["inner"], "archive");
        assert!(lines[1]["at"].as_u64().is_some_and(|at| at > 0));
    }
}
