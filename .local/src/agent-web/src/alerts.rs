//! The Alerts tab: what is firing, who owns its fix, what fired lately and every watch, from
//! `hub_core::alerts`, the reader the hub TUI's Alerts tab uses. Firing, Fixes, Watches, History
//! and the pages ntfy has not taken are each filtered, sorted and paged here by `hub_core::table`,
//! so the page only draws.
//!
//! Prometheus and Alertmanager come from the Infra tab's cache (`infra::CACHE_SECS`).
//! `fleet-bench reds` takes about 6s (more under load) and a fix moves in minutes, so its answer is kept for
//! `REDS_SECS` or until a queue write (a fix item filed or moved). The watches and the pages
//! ledger are files, read on every request, so the push that a watch changed state is answered
//! with that state. `agent-notify pending`, the pages ntfy has not taken, which History lists
//! beside its Resend button (`action_table`'s `flush`), is kept until agent-notify writes its
//! ledger (the `actions` event) or the Resend runs (`pending_written`).

use hub_core::actions::Action;
use hub_core::alerts::Pending;
use hub_core::alerts::{self, Alert, Alerts};
use hub_core::fleet::runner::Watch;
use hub_core::layout;
use hub_core::reds::Red;
use hub_core::reds::{self, Reds};
use hub_core::session_actions::System;
use hub_core::table::{self, Keys, Summary};
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::broadcast;

use crate::cache::{failed, off, EventCache};
use crate::infra;

const REDS_SECS: u64 = 120;
/// A queue write lands every 17 s or so on the lease holder and `fleet-bench reds` took 16 s on
/// average there (74 s at worst), so with no floor it ran back to back; at most once a minute, a
/// fix filed shows inside a minute (agent-web-bug-bash-1207).
// mechanism: a bound on how often a costly read reruns, no operator choice
const REDS_EVERY: Duration = Duration::from_secs(60);
/// A fix item filed, started or finished outdates the fixes and every owner.
const KINDS: [&str; 1] = ["queue"];
/// A page spooled or resent is a line in agent-notify's ledger, which the watcher names `actions`.
/// A flush that writes no ledger line shows inside this.
const PENDING_SECS: u64 = 60; // mechanism: a backstop to the actions event, which clears it
const PENDING_KINDS: [&str; 1] = ["actions"];

/// Each table's view-key prefix, the same keys the page keeps in its URL (`Keys::of`). Five tables
/// share the tab: Firing came first and keeps the plain keys, so links to it stay valid; Watches'
/// are `w`-prefixed (`wq`, `ws`, `wsort`, `wdir`), History's `h`, Fixes' `f` and the pages ntfy
/// has not taken `p`.
const WATCHES: &str = "w";
const HISTORY: &str = "h";
const FIXES: &str = "f";
const PENDING: &str = "p";

/// The read with each view applied: `watches`, `history` and `pending` are the rows their views
/// keep, `fix_rows` the page of fixes, open then settled, Fixes' view keeps (`fixes` keeps only
/// its summary line), and `rows` the firing alerts Firing's view keeps; the whole firing list is
/// not sent (`Alerts::firing` skips the wire), so the body carries each alert once.
#[derive(Serialize)]
struct Shown<'a> {
    #[serde(flatten)]
    alerts: &'a Alerts,
    rows: Vec<&'a Alert>,
    table: Summary,
    watches_table: Summary,
    history_table: Summary,
    fix_rows: Vec<&'a &'a Red>,
    fixes_table: Summary,
    pending_table: Summary,
}

/// `fleet-bench reds`'s rows as printed, split per request (`reds::split`, in-process), so the
/// kept read writes and reads back the same and survives a restart (`warm::keep_across_restarts`).
/// Beside it, `agent-notify pending`. Both are named `alerts`: the page re-reads the tab on that
/// name's `ready`, so a pending refresh that lands behind a stale answer is drawn too.
pub struct Cache {
    reds: EventCache<Result<Vec<reds::Red>, String>, REDS_SECS>,
    pending: EventCache<Result<Vec<Pending>, String>, PENDING_SECS>,
}

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        let pending = EventCache::new(events.resubscribe(), &PENDING_KINDS, "alerts");
        Cache {
            reds: EventCache::new(events, &KINDS, "alerts").at_most_every(REDS_EVERY),
            pending,
        }
    }

    /// The read, or why it panicked. A failed fixes read is shown and not kept.
    pub(crate) async fn read(&self, infra: &infra::Cache) -> Result<Alerts, String> {
        let fixes = self.reds().await;
        let infra = infra.infra().await;
        let now = chrono::Utc::now().timestamp();
        off(move || alerts::read(&infra, fixes, now)).await
    }

    /// `fleet-bench reds`, kept: this tab's fixes and the Schedules tab's open reds.
    pub(crate) async fn reds(&self) -> Result<Reds, String> {
        let rows = self.reds.get_if((), || reds::rows(&System), Result::is_ok);
        rows.await.and_then(|r| (*r).clone()).map(reds::split)
    }

    /// As `EventCache::keep_across_restarts`.
    pub fn keep_across_restarts(&self) {
        self.reds.keep_across_restarts();
    }

    /// The tab as `q` views it.
    pub async fn get(&self, infra: &infra::Cache, q: HashMap<String, String>) -> String {
        // Only the tab lists the pages waiting for ntfy, so only its read runs `agent-notify pending`.
        let (read, pending) =
            tokio::join!(self.read(infra), self.pending(|| alerts::pending(&System)));
        match read {
            Ok(mut a) => {
                alerts::with_pending(&mut a, pending);
                render(a, &q)
            }
            Err(e) => failed(&["rows"], e),
        }
    }

    /// The kept `agent-notify pending` (`read`); a failed read is shown and not kept.
    async fn pending(
        &self,
        read: impl FnOnce() -> Result<Vec<Pending>, String> + Send + 'static,
    ) -> Result<Vec<Pending>, String> {
        let kept = self.pending.get_if((), read, Result::is_ok).await;
        kept.and_then(|p| (*p).clone())
    }

    /// The Resend ran `agent-notify flush`: the next read lists the spool afresh.
    pub fn pending_written(&self) {
        self.pending.clear();
    }

    /// What fires now, one alert a place, for a machine page's alerts.
    pub async fn firing(&self, infra: &infra::Cache) -> Result<Vec<Alert>, String> {
        self.read(infra).await.map(|a| a.pages().cloned().collect())
    }
}

fn render(mut a: Alerts, q: &HashMap<String, String>) -> String {
    let (rows, watches_table) = Keys::of(q, WATCHES).view::<Watch>().summary(&a.watches);
    a.watches = rows.into_iter().cloned().collect();
    let (rows, history_table) = Keys::of(q, HISTORY).view::<Action>().summary(&a.history);
    a.history = rows.into_iter().cloned().collect();
    let k = Keys::of(q, PENDING);
    let (mut rows, mut pending_table) = k.view::<Pending>().summary(&a.pending);
    table::page(
        &mut rows,
        &mut pending_table,
        k.page(),
        layout::page_rows("pending"),
    );
    a.pending = rows.into_iter().cloned().collect();
    let fixes = std::mem::take(&mut a.fixes);
    let all: Vec<&Red> = fixes.rows().collect();
    let k = Keys::of(q, FIXES);
    let (mut fix_rows, mut fixes_table) = k.view::<&Red>().summary(&all);
    table::page(
        &mut fix_rows,
        &mut fixes_table,
        k.page(),
        layout::page_rows("fixes"),
    );
    a.fixes.summary = fixes.summary.clone();
    let (rows, table) = Keys::of(q, "").view::<Alert>().summary(&a.firing);
    serde_json::to_string(&Shown {
        alerts: &a,
        rows,
        table,
        watches_table,
        history_table,
        fix_rows,
        fixes_table,
        pending_table,
    })
    .unwrap_or_else(|e| failed(&["rows"], e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request's query, as `name=value` pairs.
    fn query(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[tokio::test]
    async fn a_second_read_does_not_run_agent_notify_pending_again_and_a_resend_does() {
        let (_tx, rx) = broadcast::channel(16);
        let c = Cache::new(rx);
        let (ran, mut runs) = tokio::sync::mpsc::unbounded_channel::<()>();
        let read = || {
            let ran = ran.clone();
            move || {
                ran.send(()).unwrap();
                Ok(vec![])
            }
        };
        c.pending(read()).await.unwrap();
        c.pending(read()).await.unwrap();
        runs.recv().await.unwrap();
        assert!(runs.try_recv().is_err(), "the second read is the kept one");
        // A Resend outdates it: the next read answers the kept list and lists the spool behind it.
        c.pending_written();
        c.pending(read()).await.unwrap();
        let behind = tokio::time::timeout(std::time::Duration::from_secs(10), runs.recv());
        assert!(behind.await.is_ok(), "a resend reads the spool again");
    }

    #[test]
    fn the_body_is_the_tab_with_the_firing_rows_its_view_keeps() {
        let row = |what: &str, state: &str| Alert {
            what: hub_core::display::Shown::note(what),
            source: "sentinel".into(),
            state: state.into(),
            ..Default::default()
        };
        let a = Alerts {
            firing: vec![row("delta", "no owner"), row("echo", "error")],
            ..Default::default()
        };
        let v: serde_json::Value =
            serde_json::from_str(&render(a, &query(&[("s", "error")]))).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["what"]["text"], "echo");
        assert!(
            v.get("firing").is_none(),
            "the list goes once, as rows: {v}"
        );
        assert_eq!(v["table"]["total"], 2);
        assert!(v["counts"].is_object() && v["watches"].is_array());
    }

    #[test]
    fn watches_and_history_each_take_their_own_view_keys_and_firing_keeps_its_own() {
        use hub_core::actions::Action;
        use hub_core::fleet::runner::Watch;
        let watch = |name: &str, state: &str, project: &str| Watch {
            name: name.into(),
            state: state.into(),
            project: project.into(),
            ..Default::default()
        };
        let page = |text: &str| Action {
            at: 1,
            actor: "sentinel".into(),
            verb: "tripped".into(),
            text: text.into(),
            priority: None,
            failed: false,
            reference: None,
            source: "agent-notify".into(),
            triage: None,
        };
        let a = Alerts {
            watches: vec![
                watch("board-open", "TRIP", "dotfiles"),
                watch("dream", "ERROR", ""),
                watch("disk", "OK", "home-config"),
            ],
            history: vec![page("Sentinel: board-open"), page("Sentinel: disk")],
            ..Default::default()
        };
        let q = query(&[("ws", "ok"), ("hq", "board")]);
        let v: serde_json::Value = serde_json::from_str(&render(a.clone(), &q)).unwrap();
        assert_eq!(v["watches"].as_array().unwrap().len(), 1);
        assert_eq!(v["watches"][0]["name"], "disk");
        assert_eq!(v["watches_table"]["total"], 3);
        assert_eq!(v["watches_table"]["state"], "ok");
        assert_eq!(v["history"].as_array().unwrap().len(), 1);
        assert_eq!(v["history"][0]["text"], "Sentinel: board-open");
        assert_eq!(v["history_table"]["total"], 2);
        // Negative control: the plain keys are Firing's, and leave both tables whole.
        let plain = query(&[("q", "board"), ("s", "ok")]);
        let v: serde_json::Value = serde_json::from_str(&render(a, &plain)).unwrap();
        assert_eq!(v["watches"].as_array().unwrap().len(), 3);
        assert_eq!(v["history"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_open_fixes_page_in_their_order_and_fpg_picks_the_page() {
        let per = layout::page_rows("fixes");
        let fixes = |n: usize| Alerts {
            fixes: Reds {
                open: (0..n)
                    .map(|i| Red {
                        slug: format!("ar-{i}"),
                        outcome: "fixing".into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        };
        let body = |a: Alerts, fpg: &str| -> serde_json::Value {
            serde_json::from_str(&render(a, &query(&[("fpg", fpg)]))).unwrap()
        };
        let v = body(fixes(per + 3), "");
        assert_eq!(v["fix_rows"].as_array().unwrap().len(), per);
        assert_eq!(v["fix_rows"][0]["slug"], "ar-0");
        assert_eq!(v["fixes_table"]["pager"]["pages"], 2);
        assert_eq!(v["fixes_table"]["shown"], per + 3);
        assert_eq!(
            v["fixes"]["open"],
            serde_json::json!([]),
            "the rows go once, as fix_rows"
        );
        let v = body(fixes(per + 3), "2");
        assert_eq!(v["fix_rows"].as_array().unwrap().len(), 3);
        assert_eq!(v["fix_rows"][0]["slug"], format!("ar-{per}"));
        assert_eq!(v["fixes_table"]["pager"]["page"], 2);
        // negative control: a list that fits on one page sends no pager.
        let v = body(fixes(3), "");
        assert_eq!(v["fix_rows"].as_array().unwrap().len(), 3);
        assert!(v["fixes_table"].get("pager").is_none());
    }

    #[test]
    fn fixes_and_the_spooled_pages_take_their_own_view_keys() {
        let red = |slug: &str, project: &str, outcome: &str| Red {
            slug: slug.into(),
            project: project.into(),
            outcome: outcome.into(),
            ..Default::default()
        };
        let page = |priority: &str, title: &str| Pending {
            at: "2026-12-07T10:00:00Z".into(),
            priority: priority.into(),
            title: hub_core::display::Shown::name(title),
        };
        let a = Alerts {
            fixes: Reds {
                open: vec![
                    red("ar-1", "dotfiles", "fixing"),
                    red("ar-2", "game", "queued"),
                ],
                settled: vec![red("ar-3", "dotfiles", "fixed")],
                ..Default::default()
            },
            pending: vec![
                page("high", "Sentinel: spend"),
                page("-", "clear Needs you"),
            ],
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&render(
            a.clone(),
            &query(&[("fq", "project:dotfiles"), ("pq", "priority:high")]),
        ))
        .unwrap();
        let slugs: Vec<&str> = v["fix_rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["ar-1"], "a facet keeps only its open fixes");
        assert_eq!(v["fixes_table"]["total"], 3, "the summary counts every fix");
        assert_eq!(v["pending"].as_array().unwrap().len(), 1);
        assert_eq!(v["pending"][0]["title"]["text"], "Sentinel: spend");
        assert_eq!(v["pending_table"]["total"], 2);
        let v: serde_json::Value = serde_json::from_str(&render(
            a.clone(),
            &query(&[("fs", "settled"), ("ps", "clear")]),
        ))
        .unwrap();
        assert_eq!(v["fix_rows"][0]["slug"], "ar-3", "the settled chip");
        assert_eq!(
            v["pending"][0]["title"]["text"], "clear Needs you",
            "the clear chip"
        );
        // Negative control: Firing's plain keys leave both whole.
        let v: serde_json::Value =
            serde_json::from_str(&render(a, &query(&[("q", "dotfiles")]))).unwrap();
        assert_eq!(v["fix_rows"].as_array().unwrap().len(), 2);
        assert_eq!(v["pending"].as_array().unwrap().len(), 2);
    }
}
