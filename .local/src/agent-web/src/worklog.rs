//! Log's Work table: one superset read (`hub_core::worklog`) kept in the event cache, narrowed
//! here by the URL's day window and the table's view, so a keystroke re-reads nothing.

use crate::cache::{EventCache, Keep};
use axum::extract::{Query, State};
use axum::Json;
use chrono::NaiveDate;
use hub_core::session_actions::System;
use hub_core::table::{self, View};
use hub_core::worklog::{self, Gathered, Window, Work};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

use crate::Shared;

/// The event kinds that mean the queue or a day-log record was written.
const KINDS: [&str; 2] = ["queue", "log"];
/// The backstop for a read no event outdated, should the watcher be down.
const READ_FOR_SECS: u64 = 30;
/// The gather took 18 s at the median on razer, so the floor sits just under the TTL
/// (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const READ_EVERY: Duration = Duration::from_secs(20);

/// The view keys carry the table's `w` prefix (table.js), the same in the URL and here.
#[derive(Deserialize, Default)]
pub struct Q {
    #[serde(default)]
    wq: String,
    #[serde(default)]
    ws: String,
    #[serde(default)]
    wsort: String,
    #[serde(default)]
    wdir: String,
    #[serde(default)]
    wpg: String,
    #[serde(default)]
    wday: String,
}

pub struct Cache(EventCache<Gathered, READ_FOR_SECS>);

impl Cache {
    /// Its read, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.0
    }

    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Cache(EventCache::new(events, &KINDS, "worklog").at_most_every(READ_EVERY))
    }
}

/// The page of rows the window and the view keep, Work's `layout::page_rows` a page.
fn shown(g: &Gathered, q: &Q, today: NaiveDate) -> Value {
    let window = Window::parse(&q.wday, today);
    let inside: Vec<&Work> = g.rows.iter().filter(|r| window.keeps(r)).collect();
    let view = View::new::<&Work>(&q.wq, &q.ws, &q.wsort, &q.wdir);
    let (mut rows, mut table) = view.summary(&inside);
    let page = q.wpg.parse().unwrap_or(1);
    table::page(
        &mut rows,
        &mut table,
        page,
        hub_core::layout::page_rows("work"),
    );
    json!({
        "rows": rows,
        "errors": g.errors,
        "today": today.to_string(),
        "items_from": g.items_from,
        "prs_from": g.prs_from,
        "table": table,
    })
}

impl Cache {
    /// The kept superset read, which the tab narrows and `warm::rest` fills at start.
    pub async fn gathered(&self) -> Arc<Gathered> {
        self.0
            // No rows means the queue read failed: show that, and read again on the next request.
            .get_if((), || worklog::read(&System), |g| !g.rows.is_empty())
            .await
            .unwrap_or_else(|e| {
                Arc::new(Gathered {
                    errors: vec![e],
                    ..Gathered::default()
                })
            })
    }
}

pub async fn get(State(s): State<Shared>, Query(q): Query<Q>) -> Json<Value> {
    let g = s.work.gathered().await;
    Json(shown(&g, &q, chrono::Local::now().date_naive()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &'static str, when: &str, project: &str) -> Work {
        Work {
            state: state.into(),
            when: Some(when.into()),
            project: project.into(),
            what: hub_core::display::Shown::name("w"),
            plan: None,
            ci: None,
            kind: None,
            pr: None,
            url: None,
            cost: None,
            slug: None,
            unproven: false,
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
    }

    #[test]
    fn the_window_narrows_before_the_view_counts_and_the_chips_follow() {
        let g = Gathered {
            rows: vec![
                row("done", "2026-11-09T01:00", "a"),
                row("done", "2026-10-01T01:00", "a"),
                row("failed", "2026-11-08T01:00", "b"),
            ],
            ..Gathered::default()
        };
        let v = shown(&g, &Q::default(), today());
        assert_eq!(v["table"]["total"], 2, "the default window is a week");
        let q = Q {
            wq: "project:b".into(),
            wday: "all".into(),
            ..Q::default()
        };
        let v = shown(&g, &q, today());
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(v["rows"][0]["state"], "failed");
    }

    #[test]
    fn past_one_page_it_sends_the_asked_page_and_its_pager() {
        let per = hub_core::layout::page_rows("work");
        let g = Gathered {
            rows: (0..per + 5)
                .map(|_| row("done", "2026-11-09T01:00", "a"))
                .collect(),
            ..Gathered::default()
        };
        let v = shown(&g, &Q::default(), today());
        assert_eq!(v["rows"].as_array().unwrap().len(), per);
        assert_eq!(v["table"]["pager"]["pages"], 2);
        assert_eq!(v["table"]["shown"], per + 5);
        let q = Q {
            wpg: "2".into(),
            ..Q::default()
        };
        let v = shown(&g, &q, today());
        assert_eq!(v["rows"].as_array().unwrap().len(), 5);
        assert_eq!(v["table"]["pager"]["page"], 2);
        let one = Gathered {
            rows: vec![row("done", "2026-11-09T01:00", "a")],
            ..Gathered::default()
        };
        assert!(shown(&one, &Q::default(), today())["table"]["pager"].is_null());
    }
}
