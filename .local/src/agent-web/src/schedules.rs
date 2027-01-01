//! The Schedules tab: everything scheduled and why, from hub-core's `schedules`. The list is
//! filtered and sorted here by `hub_core::table`, and the answer is the page hub-core describes
//! (`schedules::page`, the one the hub TUI draws too), so the page only draws.

use std::sync::Arc;

use hub_core::fleet::Paths;
use hub_core::schedules::{self, page, Schedule, Schedules};
use hub_core::session_actions::System;
use hub_core::table::{Summary, View};
use hub_core::view::Section;
use serde::{Deserialize, Serialize};

use crate::alerts;
use crate::cache::{failed, off, Keep, ReadCache};

/// A read takes seconds (unit properties, Prometheus, CI state) and a schedule changes by the
/// hour, so tabs, reloads and each keystroke of a search share one read for this long.
const CACHE_SECS: u64 = 60;

/// The table view and the row opened, the same keys the page keeps in its URL.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Query {
    pub q: String,
    pub s: String,
    pub sort: String,
    pub dir: String,
    pub open: String,
}

/// The page under the view, and the view's summary for the table's bar.
#[derive(Serialize)]
struct Shown {
    at: i64,
    table: Summary,
    page: Vec<Section>,
}

pub struct Cache(ReadCache<Schedules, CACHE_SECS>);

impl Default for Cache {
    fn default() -> Self {
        Self(ReadCache::new("schedules"))
    }
}

fn render(s: &Schedules, q: &Query) -> String {
    let view = View::new::<Schedule>(&q.q, &q.s, &q.sort, &q.dir);
    let (rows, table) = view.summary(&s.rows);
    let out = Shown {
        at: s.at,
        page: page::page(s, &rows, table.clone(), &q.open),
        table,
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["page"], e.to_string()))
}

impl Cache {
    /// Its read, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.0
    }

    /// The view `q` asks for, over the shared read and outside its lock.
    pub async fn get(&self, alerts: &alerts::Cache, q: Query) -> String {
        self.read(alerts)
            .await
            .map_or_else(|e| failed(&["rows"], e), |s| render(&s, &q))
    }

    /// The shared read, the tab's and the Overview's Schedules card's. The open reds come from the
    /// Alerts tab's cache, so `fleet-bench reds` runs once for both.
    pub async fn read(&self, alerts: &alerts::Cache) -> Result<Arc<Schedules>, String> {
        let reds = alerts.reds().await.map(|r| r.open);
        let read = off(move || {
            schedules::read_with(
                &Paths::from_env(),
                &System,
                || reds,
                || hub_core::tasks::feed(&System),
            )
        });
        self.0.get((), read).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::reading::JobState;

    #[test]
    fn the_body_is_the_rows_the_view_keeps_with_its_controls() {
        let blank = Schedule::default();
        let row = |kind: &str, name: &str, state| {
            let mut r = blank.clone();
            r.kind = kind.into();
            r.id = name.into();
            r.state = state;
            r
        };
        let s = Schedules {
            at: 300,
            ci_at: None,
            rows: vec![
                row("ci", "app / Tests", JobState::Failing),
                row("timer", "dream", JobState::Ok),
            ],
            errors: vec![],
        };
        let q = Query {
            s: JobState::Failing.word().into(),
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&render(&s, &q)).unwrap();
        let rows = &v["page"][0]["parts"][2]["rows"];
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["cells"][1]["v"], "app / Tests");
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(v["page"].as_array().unwrap().len(), 1, "no row open");
        let open = Query {
            open: "ci|app / Tests".into(),
            ..q
        };
        let v: serde_json::Value = serde_json::from_str(&render(&s, &open)).unwrap();
        assert_eq!(v["page"][1]["id"], "detail");
    }
}
