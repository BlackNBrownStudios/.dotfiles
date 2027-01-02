//! Log's Actions section: everything the fleet's machinery did (shepherd, dispatch, pages, failed
//! runs, the queue), read by `hub_core::actions`, the same reader as `hub actions` and the
//! briefing's digest. Each Sentinel trip is triaged against the Alerts tab's cached `fleet-bench
//! reds`, so it runs once for both tabs.

use crate::cache::EventCache;
use axum::extract::{Query, State};
use axum::Json;
use hub_core::actions::{self, Action, Gathered};
use hub_core::layout;
use hub_core::reds::Red;
use hub_core::table::View;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::Shared;

const HOURS_DEFAULT: i64 = 24;
/// A week: the shepherd log's busiest days hold about 1000 entries.
// limit(size): the entries one read folds; a longer window is cut to it, not refused
const HOURS_MAX: i64 = 168;
/// The event kinds that mean a ledger this section reads was written (`outbox` is also the
/// chain event log's).
const KINDS: [&str; 4] = ["actions", "fleet", "queue", "outbox"];
/// The backstop for a read no event outdated, should the watcher be down.
const READ_FOR_SECS: u64 = 15;

#[derive(Deserialize, Default)]
pub struct Q {
    hours: Option<i64>,
    /// The table's view, as hub_core::table reads it.
    #[serde(default)]
    q: String,
    #[serde(default)]
    s: String,
    #[serde(default)]
    sort: String,
    #[serde(default)]
    dir: String,
    #[serde(default)]
    pg: String,
}

fn window(hours: Option<i64>) -> i64 {
    hours.unwrap_or(HOURS_DEFAULT).clamp(1, HOURS_MAX) * 3600
}

/// The section `actions::page` describes over the page of rows `q`'s view keeps (Actions'
/// `layout::page_rows` a page), and the table's summary; `counts` still covers the whole window.
fn shown(g: &Gathered, q: &Q, now: i64) -> Value {
    let view = View::new::<Action>(&q.q, &q.s, &q.sort, &q.dir);
    let (rows, table) = view.shown_page(
        &g.actions,
        q.pg.parse().unwrap_or(1),
        layout::page_rows("actions"),
    );
    let hours = window(q.hours) / 3600;
    let page = [actions::page::page(g, &rows, table.clone(), hours, now)];
    json!({ "page": page, "counts": g.counts, "table": table })
}

/// `actions::window` over the kept list of every item (`queue::Cache::ever`), so only the ledgers are
/// read, each Sentinel trip triaged against `reds` (the Alerts tab's cached read). The whole
/// window, not `gather`'s first `MAX_ACTIONS`: `shown` pages it, so the pager reaches its end.
fn read(
    span: i64,
    items: &Result<Vec<hub_core::queue::Item>, String>,
    reds: Result<Vec<Red>, String>,
) -> Gathered {
    let now = agent_core::now();
    let (items, err) = match items {
        Ok(items) => (items.as_slice(), None),
        Err(e) => (&[][..], Some(format!("agent-queue list: {e}"))),
    };
    let mut g = actions::window(&actions::Paths::from_env(), now - span, items);
    g.errors
        .extend(err.map(|e| hub_core::display::Shown::note(&e)));
    actions::triaged(&mut g, Some(reds), items);
    g
}

/// The last read, so typing in the search box does not re-read every ledger.
pub struct Cache(EventCache<Gathered, READ_FOR_SECS, i64>);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Cache(EventCache::new(events, &KINDS, "actions"))
    }

    /// `span` seconds of actions.
    async fn gathered<F>(&self, span: i64, read: F) -> Arc<Gathered>
    where
        F: FnOnce(i64) -> Gathered + Send + 'static,
    {
        self.0
            .get(span, move || read(span))
            .await
            .unwrap_or_else(|e| {
                Arc::new(Gathered {
                    errors: vec![hub_core::display::Shown::note(&e)],
                    ..Gathered::default()
                })
            })
    }
}

/// `hours` of actions (a day when None) over the kept list of every item, since a window crosses
/// midnight and the day's list holds only today's finished ones; `warm::rest` fills the day at start.
pub async fn kept(s: &Shared, hours: Option<i64>) -> Arc<Gathered> {
    let items = s.queue.ever().await;
    let reds = actions::all_reds(s.alerts.reds().await);
    s.actions
        .gathered(window(hours), move |span| read(span, &items, reds))
        .await
}

pub async fn get(State(s): State<Shared>, Query(q): Query<Q>) -> Json<Value> {
    let g = kept(&s, q.hours).await;
    Json(shown(&g, &q, agent_core::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_defaults_to_a_day_and_is_clamped_to_a_week() {
        assert_eq!(window(None), 24 * 3600);
        assert_eq!(window(Some(0)), 3600);
        assert_eq!(window(Some(-5)), 3600);
        assert_eq!(window(Some(72)), 72 * 3600);
        assert_eq!(window(Some(10_000)), 168 * 3600);
    }

    // Paused: the refresh an event starts waits out the cache's floor, which the clock skips.
    #[tokio::test(start_paused = true)]
    async fn a_read_is_kept_until_an_event_says_a_ledger_changed() {
        let (tx, rx) = broadcast::channel(8);
        let c = Cache::new(rx);
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        // Each read says it ran, so the one behind a stale answer is awaited, not slept on.
        let (ran, mut done) = tokio::sync::mpsc::unbounded_channel();
        let count = || {
            let (reads, ran) = (reads.clone(), ran.clone());
            move |_| {
                reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = ran.send(());
                Gathered::default()
            }
        };
        let n = || reads.load(std::sync::atomic::Ordering::SeqCst);
        c.gathered(3600, count()).await;
        c.gathered(3600, count()).await;
        assert_eq!(n(), 1, "a view change reuses the read");
        tx.send(r#"{"kind":"transcript"}"#.to_string()).unwrap();
        c.gathered(3600, count()).await;
        assert_eq!(n(), 1, "an event about something else does not outdate it");
        tx.send(r#"{"kind":"queue"}"#.to_string()).unwrap();
        c.gathered(3600, count()).await;
        done.recv().await;
        done.recv().await;
        assert_eq!(n(), 2, "a ledger's event does, behind the answer");
        c.gathered(7200, count()).await;
        assert_eq!(n(), 3, "another window is another read");
        let failed = c.gathered(3600, |_| panic!("read failed")).await;
        assert_eq!(failed.errors.len(), 1);
        c.gathered(3600, count()).await;
        assert_eq!(n(), 4, "a failed read is not kept");
    }

    #[test]
    fn the_view_narrows_the_rows_and_not_the_window_counts() {
        let row = |at, actor: &str| Action::new(at, actor, "nudge", "t", "shepherd");
        let actions = vec![row(2, "shepherd"), row(1, "dispatch")];
        let g = Gathered {
            counts: actions::counts(&actions),
            actions,
            ..Gathered::default()
        };
        let q = Q {
            q: "actor:shepherd".into(),
            ..Q::default()
        };
        let v = shown(&g, &q, 1000);
        assert_eq!(
            v["page"][0]["parts"][0]["rows"].as_array().unwrap().len(),
            1
        );
        assert_eq!(v["table"]["shown"], 1);
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(v["counts"]["dispatch"]["nudge"], 1);
        assert!(v["table"]["pager"].is_null(), "one page sends no pager");
    }

    #[test]
    fn past_one_page_it_sends_the_asked_page_and_its_pager() {
        let per = layout::page_rows("actions");
        let actions: Vec<Action> = (0..per as i64 + 3)
            .map(|at| Action::new(at, "shepherd", "nudge", "t", "shepherd"))
            .collect();
        let g = Gathered {
            actions,
            ..Gathered::default()
        };
        let v = shown(&g, &Q::default(), 1000);
        assert_eq!(
            v["page"][0]["parts"][0]["rows"].as_array().unwrap().len(),
            per
        );
        assert_eq!(v["table"]["pager"]["pages"], 2);
        assert_eq!(v["table"]["shown"], per + 3);
        let q = Q {
            pg: "2".into(),
            ..Q::default()
        };
        let v = shown(&g, &q, 1000);
        assert_eq!(
            v["page"][0]["parts"][0]["rows"].as_array().unwrap().len(),
            3
        );
        assert_eq!(v["table"]["pager"]["page"], 2);
    }
}
