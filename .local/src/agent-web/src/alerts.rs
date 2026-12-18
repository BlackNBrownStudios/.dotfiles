//! The Alerts tab: what is firing, who owns its fix, what fired lately and every watch, from
//! `hub_core::alerts`, the reader the hub TUI's Alerts tab uses. Firing, Fixes, Watches, History
//! and the pages ntfy has not taken are each filtered, sorted and paged here by `hub_core::table`,
//! so the page only draws.
//!
//! Prometheus and Alertmanager come from the Infra tab's cache (`infra::CACHE_SECS`).
//! `fleet-bench reds` takes about 6s (more under load) and a fix moves in minutes, so its answer is
//! kept for `REDS_SECS` or until a queue write (a fix item filed or moved). The read that joins
//! them with the watches, holds and the pages ledger (`alerts::read`, file reads and the join, most
//! of a request) is kept while the reds read and the infra answer under it are the same ones, until
//! a watch changes state or a ledger it reads moves (`READ_KINDS`), and until this server writes a
//! hold or runs a watch control (`written`). The Overview's Alerts card waits a quarter second on
//! that read and draws the newest one that landed (`latest`) while a newer key reads, so it never
//! says reading at a refresh. The body each view asks for is kept on that read
//! (`cache::ViewCache`). `agent-notify pending`, the pages ntfy has not taken, which History lists
//! beside its Resend button (`action_table`'s `flush`) and Health's ntfy line counts
//! (`alerts::pulse`), is read for every body and kept until agent-notify writes its
//! ledger (the `actions` event) or the Resend runs (`pending_written`).
//!
//! The list sends what the tables draw: a firing row's words (what it checks, what to do, its probe
//! output) and a rule's alerts, one Alertmanager rule had 257, are its own read, `/api/alerts/row`,
//! which an opened row makes (733 KB a read on 2026-12-07, now held under 100 KB by a test).

use axum::extract::{Query, State};
use axum::Json;
use hub_core::actions::Action;
use hub_core::alerts::Pending;
use hub_core::alerts::{self, Alert, Alerts};
use hub_core::display::Shown;
use hub_core::fleet::runner::{self, Watch};
use hub_core::infra::Infra;
use hub_core::layout;
use hub_core::reds::Red;
use hub_core::reds::{self, Reds};
use hub_core::session_actions::System;
use hub_core::settings_live::{self, QuarantineReq, UnquarantineReq, WatchReq};
use hub_core::table::{self, Keys, Summary};
use hub_core::vocab::Level as Tone;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

use crate::cache::{failed, EventCache, Keep, Same, ViewCache, KEPT_VIEW_SECS};
// The reds read follows the queue's event kinds: a fix item filed, started or finished outdates it.
use crate::queue::KINDS;
use crate::{infra, Shared};

const REDS_SECS: u64 = 120;
/// A queue write lands every 17 s or so on the lease holder and `fleet-bench reds` took 16 s on
/// average there (74 s at worst), so with no floor it ran back to back; at most once a minute, a
/// fix filed shows inside a minute (agent-web-bug-bash-1207).
// mechanism: a bound on how often a costly read reruns, no operator choice
const REDS_EVERY: Duration = Duration::from_secs(60);
/// A page spooled or resent is a line in agent-notify's ledger, which the watcher names `actions`.
/// A flush that writes no ledger line shows inside this.
const PENDING_SECS: u64 = 60; // mechanism: a backstop; the actions event outdates it
const PENDING_KINDS: [&str; 1] = ["actions"];
/// A watch's state file (`alerts`) and the pages ledger (`actions`) push; a hold set from a shell
/// and a watch's run times do not, so the joined read is read again behind a request this old.
const READ_KINDS: [&str; 2] = ["alerts", "actions"];
const READ_SECS: u64 = 30; // mechanism: a backstop for the files no event names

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
/// its summary line), and `rows` the firing alerts Firing's view keeps, each once.
#[derive(Serialize)]
struct Body<'a> {
    at: i64,
    #[serde(flatten, serialize_with = "hub_core::home::toned")]
    level: hub_core::home::Level,
    health: &'a [hub_core::home::Chip],
    /// Health's ntfy, agents and ci lines (`alerts::pulse`), drawn above the chips.
    pulse: Vec<alerts::PulseLine>,
    fixes: Reds,
    history: Vec<&'a Action>,
    watches: Vec<WatchRow<'a>>,
    /// The lengths a watch's quarantine may take, in hours.
    quarantine_hours: &'static [u32],
    counts: &'a alerts::Counts,
    strip: &'a std::collections::BTreeMap<&'static str, usize>,
    errors: Vec<Shown>,
    pending: Vec<&'a Pending>,
    rows: Vec<FiringRow<'a>>,
    table: Summary,
    watches_table: Summary,
    history_table: Summary,
    fix_rows: Vec<&'a &'a Red>,
    fixes_table: Summary,
    pending_table: Summary,
}

/// A firing row as Firing's table draws it. What it checks, what to do, its probe output and a
/// rule's alerts are the opened row's read (`row`).
#[derive(Serialize)]
struct FiringRow<'a> {
    sev: &'a str,
    what: &'a Shown,
    project: &'a str,
    system: &'a str,
    source: &'a str,
    since: Option<i64>,
    owner: &'a str,
    state: &'a str,
    sev_level: &'a Tone,
    state_level: &'a Tone,
    #[serde(skip_serializing_if = "str::is_empty")]
    slug: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    owner_href: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    fixing_by: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pr_url: Option<&'a str>,
    /// Part of the row's key (`RowQuery`).
    place: &'a str,
    /// A rule's alert count, one per place it fires; none on a row of its own.
    #[serde(skip_serializing_if = "is_zero")]
    alerts: usize,
    /// A rule with one alert: that alert's words, drawn beside the rule's.
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<&'a Shown>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl<'a> FiringRow<'a> {
    fn of(a: &'a Alert) -> Self {
        FiringRow {
            sev: &a.sev,
            what: &a.what,
            project: &a.project,
            system: &a.system,
            source: &a.source,
            since: a.since,
            owner: &a.owner,
            state: &a.state,
            sev_level: &a.sev_level,
            state_level: &a.state_level,
            slug: &a.slug,
            owner_href: &a.owner_href,
            fixing_by: &a.fixer,
            pr_url: a.pr_url.as_deref(),
            place: &a.location,
            alerts: a.pages.len(),
            page: match a.pages.as_slice() {
                [one] => Some(&one.what),
                _ => None,
            },
        }
    }
}

/// A watch as Watches' table draws it: what it checks, what to do and its last output are the
/// Firing row's, once it trips.
#[derive(Serialize)]
struct WatchRow<'a> {
    name: &'a str,
    state: &'a str,
    level: &'a Tone,
    severity: &'a str,
    project: &'a str,
    system: &'a str,
    since: Option<i64>,
    lastrun: Option<i64>,
    place: &'a str,
    /// Skipped by Sentinel until resumed; `state` is the one it froze at.
    paused: bool,
    quarantine: Option<&'a runner::Quarantine>,
    /// A live red: the row offers a quarantine (`settings_live::quarantine_argv`).
    can_quarantine: bool,
    what: &'a Shown,
}

impl<'a> WatchRow<'a> {
    fn of(w: &'a Watch) -> Self {
        WatchRow {
            name: &w.watch,
            state: &w.state,
            level: &w.level,
            severity: &w.severity,
            project: &w.project,
            system: &w.system,
            since: w.since,
            lastrun: w.lastrun,
            place: w.place.full(),
            paused: w.paused,
            quarantine: w.quarantine.as_ref(),
            can_quarantine: w.can_quarantine(),
            what: &w.what,
        }
    }
}

type RedsRead = Result<Vec<reds::Red>, String>;
type PendingRead = Result<Vec<Pending>, String>;
/// The reds read and the infra answer the joined read was made from, and the writes before it.
type ReadKey = (
    Result<Same<RedsRead>, String>,
    Same<(Infra, Map<String, Value>)>,
    u64,
);
/// The joined read and the pending list a body was drawn from, and the view.
type ShownKey = (
    Same<Alerts>,
    Result<Same<PendingRead>, String>,
    HashMap<String, String>,
);

/// `fleet-bench reds`'s rows as printed, split per request (`reds::split`, in-process), so the
/// kept read writes and reads back the same and survives a restart (`warm::kept`); the joined read
/// over it; `agent-notify pending`; and the body per view. The reads are named `alerts`: the page
/// re-reads the tab on that name's `ready`, so a refresh that lands behind a stale answer is drawn.
pub struct Cache {
    reds: EventCache<RedsRead, REDS_SECS>,
    joined: EventCache<Alerts, READ_SECS, ReadKey>,
    /// Bumped by each write this server makes to what the joined read reads (`written`): a new
    /// key, so the read after a write waits for one that shows it.
    writes: AtomicU64,
    pending: EventCache<PendingRead, PENDING_SECS>,
    shown: ViewCache<String, KEPT_VIEW_SECS, ShownKey>,
    /// The newest joined read that landed, whatever key it was read for: a bounded reader (the
    /// Overview's Alerts card) draws it while a read for a newer key runs (`latest`).
    latest: std::sync::Mutex<Option<Latest>>,
}

/// A landed joined read, with when its read started and when it landed.
struct Latest {
    started: Instant,
    landed: Instant,
    read: Arc<Alerts>,
}

/// How old `latest` may be and still be drawn: several missed reds refreshes (`REDS_EVERY`), past
/// which the card says reading again, never a long-dead read as current.
// mechanism: a bound on a stand-in for a read that is overdue, no operator choice
const LATEST_MAX: Duration = Duration::from_secs(300);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        let pending = EventCache::new(events.resubscribe(), &PENDING_KINDS, "alerts");
        let joined = EventCache::new(events.resubscribe(), &READ_KINDS, "alerts");
        Cache {
            reds: EventCache::new(events, &KINDS, "alerts").at_most_every(REDS_EVERY),
            joined,
            writes: AtomicU64::new(0),
            pending,
            shown: ViewCache::new("alerts-view"),
            latest: std::sync::Mutex::new(None),
        }
    }

    /// The newest joined read that landed within `LATEST_MAX`, or None. Every refresh of the reds
    /// read or the infra answer is a new key and a cold `read` (the file reads and the join, a
    /// second or more under load), so a reader that waits only a quarter second would say
    /// reading at each one; this is the answer a kept read gives meanwhile, and the page reads
    /// again when the new one lands (`cache::ready`). A write this server makes drops it
    /// (`written`): the card then says reading, never the state from before the write.
    pub(crate) fn latest(&self) -> Option<Arc<Alerts>> {
        self.latest_at(Instant::now())
    }

    fn latest_at(&self, now: Instant) -> Option<Arc<Alerts>> {
        let l = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        l.as_ref()
            .filter(|l| now.saturating_duration_since(l.landed) < LATEST_MAX)
            .map(|l| l.read.clone())
    }

    /// A read that started at `started` landed: it is the newest unless one that started later
    /// already is (two readers overlap, and the older may land last).
    fn landed(&self, started: Instant, read: &Arc<Alerts>) {
        let mut l = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        if l.as_ref().is_none_or(|l| l.started <= started) {
            *l = Some(Latest {
                started,
                landed: Instant::now(),
                read: read.clone(),
            });
        }
    }

    /// The joined read, or why it panicked. A failed fixes read is shown and not kept.
    pub(crate) async fn read(&self, infra: &infra::Cache) -> Result<Arc<Alerts>, String> {
        let started = Instant::now();
        let (rows, answer) = tokio::join!(self.rows(), infra.answer());
        let key = (
            Same::of_read(&rows),
            Same::of(&answer),
            self.writes.load(Ordering::SeqCst),
        );
        let read = move || {
            let fixes = rows.and_then(|r| (*r).clone()).map(reds::split);
            alerts::read(&answer.0, fixes, chrono::Utc::now().timestamp())
        };
        let a = self.joined.get(key, read).await?;
        self.landed(started, &a);
        Ok(a)
    }

    /// `fleet-bench reds`, as its cache keeps it.
    async fn rows(&self) -> Result<Arc<RedsRead>, String> {
        let rows = self.reds.get_if((), || reds::rows(&System), Result::is_ok);
        rows.await
    }

    /// `fleet-bench reds`, kept: this tab's fixes and the Schedules tab's open reds.
    pub(crate) async fn reds(&self) -> Result<Reds, String> {
        self.rows()
            .await
            .and_then(|r| (*r).clone())
            .map(reds::split)
    }

    /// Its reds read, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.reds
    }

    /// The tab as `q` views it.
    pub async fn get(&self, infra: &infra::Cache, q: HashMap<String, String>) -> String {
        // Every body reads `agent-notify pending` (kept, `PENDING_SECS`): History lists the pages
        // waiting for ntfy and Health's ntfy line counts them, so the line never lacks the read.
        let (read, pending) =
            tokio::join!(self.read(infra), self.pending(|| alerts::pending(&System)));
        let a = match read {
            Ok(a) => a,
            Err(e) => return failed(&["rows"], e),
        };
        let key = (Same::of(&a), Same::of_read(&pending), q.clone());
        let draw = move || {
            let spooled = pending.as_ref().and_then(|p| (**p).as_ref());
            render(&a, spooled, &q)
        };
        self.shown.body(key, &["rows"], draw).await
    }

    /// The kept `agent-notify pending` (`read`), as its cache keeps it; a failed read is shown
    /// and not kept.
    async fn pending(
        &self,
        read: impl FnOnce() -> PendingRead + Send + 'static,
    ) -> Result<Arc<PendingRead>, String> {
        self.pending.get_if((), read, Result::is_ok).await
    }

    /// The Resend ran `agent-notify flush`: the next read lists the spool afresh.
    pub fn pending_written(&self) {
        self.pending.clear();
    }

    /// This server set or released a hold, or ran a watch's control: the next read is a new one.
    pub fn written(&self) {
        self.writes.fetch_add(1, Ordering::SeqCst);
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// What fires now, one alert a place, for a machine page's alerts.
    pub async fn firing(&self, infra: &infra::Cache) -> Result<Vec<Alert>, String> {
        self.read(infra).await.map(|a| a.pages().cloned().collect())
    }

    /// The firing row `q` names, whole: its words and a rule's alerts (`/api/alerts/row`).
    async fn row(&self, infra: &infra::Cache, q: &RowQuery) -> Result<RowBody, String> {
        self.read(infra).await.map(|a| row_of(&a, q))
    }
}

/// The firing row of `a` that `q` names, whole.
fn row_of(a: &Alerts, q: &RowQuery) -> RowBody {
    let row = a.firing.iter().find(|r| q.names(r)).cloned();
    RowBody { at: a.at, row }
}

/// One firing row and when the read it came from was made; no row once it stopped firing.
#[derive(Serialize)]
pub struct RowBody {
    at: i64,
    row: Option<Alert>,
}

/// A firing row's key, its source, what and place, as the page keys an opened row (alerts.js
/// `alertKey`); each its own field, so a `|` in one never names another row.
#[derive(Deserialize)]
pub struct RowQuery {
    source: String,
    what: String,
    place: String,
}

impl RowQuery {
    fn names(&self, a: &Alert) -> bool {
        a.source == self.source && a.what.full() == self.what && a.location == self.place
    }
}

/// The tab's list, an opened row's read, and Watches' pause and quarantine (Settings' until
/// 2026-12-18), each checked by `settings_live` against every watch now.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/alerts", axum::routing::get(list))
        .route("/api/alerts/row", axum::routing::get(row))
        .route("/api/alerts/watch", axum::routing::post(watch))
        .route("/api/alerts/quarantine", axum::routing::post(quarantine))
        .route(
            "/api/alerts/unquarantine",
            axum::routing::post(unquarantine),
        )
}

/// Pause or resume one Sentinel watch.
async fn watch(
    State(s): State<Shared>,
    Json(b): Json<WatchReq>,
) -> crate::ApiResult<axum::http::StatusCode> {
    watch_act(&s, move |r| settings_live::watch(r, &b)).await
}

/// Park a red watch under its owner for a span (`watch-companion-loop quarantine`).
async fn quarantine(
    State(s): State<Shared>,
    Json(b): Json<QuarantineReq>,
) -> crate::ApiResult<axum::http::StatusCode> {
    watch_act(&s, move |r| settings_live::quarantine(r, &b)).await
}

/// End a quarantine early (`watch-companion-loop unquarantine`).
async fn unquarantine(
    State(s): State<Shared>,
    Json(b): Json<UnquarantineReq>,
) -> crate::ApiResult<axum::http::StatusCode> {
    watch_act(&s, move |r| settings_live::unquarantine(r, &b)).await
}

/// A watch control's write; the next read is a new one whether it worked or not, since a pause
/// renames the manifest and a quarantine writes the store, and no file event covers either.
async fn watch_act(
    s: &Shared,
    f: impl FnOnce(&dyn hub_core::session_actions::Runner) -> Result<String, String> + Send + 'static,
) -> crate::ApiResult<axum::http::StatusCode> {
    let r = crate::queue::act(f).await;
    s.alerts.written();
    r
}

/// `/api/alerts`: the tab as the view keys ask for it.
async fn list(
    State(s): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> impl axum::response::IntoResponse {
    let json = [(axum::http::header::CONTENT_TYPE, "application/json")];
    (json, s.alerts.get(&s.infra, q).await)
}

/// `/api/alerts/row?source=&what=&place=`: an opened firing row's words and a rule's alerts, from
/// the newest kept read, which is the list's unless a newer one landed since.
async fn row(
    State(s): State<Shared>,
    Query(q): Query<RowQuery>,
) -> crate::ApiResult<Json<RowBody>> {
    s.alerts
        .row(&s.infra, &q)
        .await
        .map(Json)
        .map_err(|e| crate::bad(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// The body of `a` with `pending` beside it (a failed `agent-notify pending` is an error line and
/// the ntfy line's no data), each table's rows the view `q` keeps.
fn render(
    a: &Alerts,
    pending: Result<&Vec<Pending>, &String>,
    q: &HashMap<String, String>,
) -> String {
    let (watches, watches_table) = Keys::of(q, WATCHES).view::<Watch>().summary(&a.watches);
    let (history, history_table) = Keys::of(q, HISTORY).view::<Action>().summary(&a.history);
    let (spooled, err) = match pending {
        Ok(p) => (p.as_slice(), None),
        Err(e) => (&[][..], Some(e.as_str())),
    };
    let k = Keys::of(q, PENDING);
    let (mut pending, mut pending_table) = k.view::<Pending>().summary(spooled);
    table::page(
        &mut pending,
        &mut pending_table,
        k.page(),
        layout::page_rows("pending"),
    );
    let all: Vec<&Red> = a.fixes.rows().collect();
    let k = Keys::of(q, FIXES);
    let (mut fix_rows, mut fixes_table) = k.view::<&Red>().summary(&all);
    table::page(
        &mut fix_rows,
        &mut fixes_table,
        k.page(),
        layout::page_rows("fixes"),
    );
    let (rows, table) = Keys::of(q, "").view::<Alert>().summary(&a.firing);
    serde_json::to_string(&Body {
        at: a.at,
        level: a.level,
        health: &a.health,
        pulse: alerts::pulse(
            a,
            err.map_or(Ok(spooled), Err),
            chrono::Utc::now().timestamp(),
        ),
        fixes: Reds {
            summary: a.fixes.summary.clone(),
            ..Default::default()
        },
        history,
        watches: watches.into_iter().map(WatchRow::of).collect(),
        quarantine_hours: &hub_core::settings_live::QUARANTINE_HOURS,
        counts: &a.counts,
        strip: &a.strip,
        errors: [&a.errors[..], &Shown::notes(err)].concat(),
        pending,
        rows: rows.into_iter().map(FiringRow::of).collect(),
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
    /// The most a list read may send (`a_realistic_tab_is_under_its_cap_and_still_draws_every_table`).
    const BODY_MAX: usize = 100_000;
    use super::*;

    /// A request's query, as `name=value` pairs.
    fn query(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_last_landed_read_stands_in_only_while_young_newest_and_unwritten() {
        let (_tx, rx) = broadcast::channel(16);
        let c = Cache::new(rx);
        assert!(c.latest().is_none(), "before a read lands there is none");
        let (t0, new, old) = (
            Instant::now(),
            Arc::new(Alerts::default()),
            Arc::new(Alerts::default()),
        );
        c.landed(t0 + Duration::from_secs(2), &new);
        c.landed(t0, &old);
        assert!(
            Arc::ptr_eq(&c.latest().unwrap(), &new),
            "a read that started earlier and landed later does not replace it"
        );
        let late = Instant::now() + LATEST_MAX + Duration::from_secs(1);
        assert!(c.latest_at(late).is_none(), "an overdue read is not drawn");
        c.written();
        assert!(c.latest().is_none(), "a write drops it");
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
            serde_json::from_str(&render(&a, Ok(&vec![]), &query(&[("s", "error")]))).unwrap();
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
            watch: name.into(),
            state: state.into(),
            project: project.into(),
            ..Default::default()
        };
        let page = |text: &str| Action::new(1, "sentinel", "tripped", text, "agent-notify");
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
        let v: serde_json::Value = serde_json::from_str(&render(&a, Ok(&vec![]), &q)).unwrap();
        assert_eq!(v["watches"].as_array().unwrap().len(), 1);
        assert_eq!(v["watches"][0]["name"], "disk");
        assert_eq!(v["watches_table"]["total"], 3);
        assert_eq!(v["watches_table"]["state"], "ok");
        assert_eq!(v["history"].as_array().unwrap().len(), 1);
        assert_eq!(v["history"][0]["text"]["text"], "Sentinel: board-open");
        assert_eq!(v["history_table"]["total"], 2);
        // Negative control: the plain keys are Firing's, and leave both tables whole.
        let plain = query(&[("q", "board"), ("s", "ok")]);
        let v: serde_json::Value = serde_json::from_str(&render(&a, Ok(&vec![]), &plain)).unwrap();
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
                        result: "fixing".into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        };
        let body = |a: Alerts, fpg: &str| -> serde_json::Value {
            serde_json::from_str(&render(&a, Ok(&vec![]), &query(&[("fpg", fpg)]))).unwrap()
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
            result: outcome.into(),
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
            ..Default::default()
        };
        let spooled = vec![
            page("high", "Sentinel: spend"),
            page("-", "clear Needs you"),
        ];
        let view = |q: &[(&str, &str)]| -> serde_json::Value {
            serde_json::from_str(&render(&a, Ok(&spooled), &query(q))).unwrap()
        };
        let v = view(&[("fq", "project:dotfiles"), ("pq", "priority:high")]);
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
        let v = view(&[("fs", "settled"), ("ps", "clear")]);
        assert_eq!(v["fix_rows"][0]["slug"], "ar-3", "the settled chip");
        assert_eq!(
            v["pending"][0]["title"]["text"], "clear Needs you",
            "the clear chip"
        );
        // Negative control: Firing's plain keys leave both whole.
        let v = view(&[("q", "dotfiles")]);
        assert_eq!(v["fix_rows"].as_array().unwrap().len(), 2);
        assert_eq!(v["pending"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_spool_that_could_not_be_listed_is_an_error_line_and_no_rows() {
        let down = "agent-notify pending: timed out".to_string();
        let a = Alerts::default();
        let v: serde_json::Value =
            serde_json::from_str(&render(&a, Err(&down), &query(&[]))).unwrap();
        assert_eq!(v["pending"], serde_json::json!([]));
        assert_eq!(v["errors"][0]["text"], serde_json::json!(down));
        assert_eq!(v["pulse"][0]["name"], "ntfy");
        assert_eq!(v["pulse"][0]["tone"], "neutral", "no data, never ok");
        assert_eq!(v["pulse"][0]["why"]["text"], down.as_str());
    }

    /// Words as long as razer's: a watch's what-it-checks, what-to-do and probe output run to
    /// hundreds of characters each.
    fn words(what: &str, n: usize) -> String {
        format!("{what} ").repeat(n / (what.len() + 1) + 1)
    }

    /// The tab as razer read it on 2026-12-07 (733 KB): 47 firing rows, one Alertmanager rule
    /// firing in 257 places, 132 watches and 50 pages of history.
    fn razer() -> Alerts {
        let alert = |i: usize| Alert {
            sev: "high".into(),
            what: Shown::note(&format!("watch-{i} tripped")),
            project: "dotfiles".into(),
            system: "fleet".into(),
            source: "sentinel".into(),
            owner: "no owner".into(),
            state: "trip".into(),
            about: Shown::note(&words("checks the thing", 170)),
            location: format!("razer-laptop:/srv/{i}"),
            action: Shown::next(&words("run the fix", 200)),
            probe_output: words("probe said no", 250),
            ..Default::default()
        };
        let mut firing: Vec<Alert> = (0..47).map(alert).collect();
        firing[0].source = "alertmanager".into();
        firing[0].pages = (0..257).map(alert).collect();
        let watches = (0..132)
            .map(|i| Watch {
                watch: format!("watch-{i}"),
                state: "OK".into(),
                severity: "high".into(),
                project: "dotfiles".into(),
                system: "fleet".into(),
                place: Shown::sub(&format!("razer-laptop:/srv/{i}")),
                what: Shown::note(&words("what the watch checks", 320)),
                action: Shown::next(&words("what to do when it trips", 310)),
                probe_output: words("last probe output", 100),
                ..Default::default()
            })
            .collect();
        let history = (0..50)
            .map(|i| {
                Action::new(
                    i,
                    "sentinel",
                    "tripped",
                    &format!("Sentinel: watch-{i} tripped, see the Alerts tab"),
                    "agent-notify",
                )
            })
            .collect();
        Alerts {
            firing,
            watches,
            history,
            ..Default::default()
        }
    }

    #[test]
    fn a_realistic_tab_is_under_its_cap_and_still_draws_every_table() {
        let a = razer();
        let body = render(&a, Ok(&vec![]), &query(&[]));
        assert!(body.len() < BODY_MAX, "the list sends {} bytes", body.len());
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 47, "every firing row");
        assert_eq!(v["watches"].as_array().unwrap().len(), 132, "every watch");
        // The history tab still shows its history.
        assert_eq!(v["history"].as_array().unwrap().len(), 50);
        assert_eq!(
            v["history"][49]["text"]["text"],
            "Sentinel: watch-49 tripped, see the Alerts tab"
        );
        // A rule says how many alerts it has; a row draws what Firing and Watches draw.
        assert_eq!(v["rows"][0]["alerts"], 257);
        assert!(v["rows"][0].get("pages").is_none());
        assert!(
            v["rows"][1].get("alerts").is_none(),
            "a row of its own has none"
        );
        assert_eq!(
            v["rows"][1]["place"], "razer-laptop:/srv/1",
            "its key needs the place"
        );
        for k in ["about", "action", "evidence"] {
            assert!(
                v["rows"][1].get(k).is_none(),
                "{k} is the opened row's read"
            );
            assert!(
                v["watches"][0].get(k).is_none(),
                "{k} is not drawn in Watches"
            );
        }
        assert_eq!(v["watches"][0]["lastrun"], serde_json::Value::Null);
        assert_eq!(v["watches"][0]["place"], "razer-laptop:/srv/0");
        // negative control: the rows whole are past the cap on their own.
        let whole = serde_json::to_string(&a.firing).unwrap();
        assert!(
            whole.len() > BODY_MAX,
            "the fixture is as big as razer's: {}",
            whole.len()
        );
    }

    #[test]
    fn a_rule_with_one_alert_carries_its_words_and_the_opened_row_reads_it_whole() {
        let mut a = razer();
        let one = a.firing[0].pages[3].clone();
        a.firing[1].pages = vec![one.clone()];
        let v: serde_json::Value =
            serde_json::from_str(&render(&a, Ok(&vec![]), &query(&[]))).unwrap();
        assert_eq!(v["rows"][1]["alerts"], 1);
        assert_eq!(v["rows"][1]["page"]["text"], "watch-3 tripped");
        // The opened row: the key the page sends names it, words and alerts included.
        let key = |r: &Alert| RowQuery {
            source: r.source.clone(),
            what: r.what.full().to_string(),
            place: r.location.clone(),
        };
        let got = serde_json::to_value(row_of(&a, &key(&a.firing[0]))).unwrap();
        assert_eq!(got["row"]["pages"].as_array().unwrap().len(), 257);
        assert_eq!(
            got["row"]["about"],
            serde_json::to_value(&a.firing[0].about).unwrap()
        );
        let got = serde_json::to_value(row_of(&a, &key(&a.firing[2]))).unwrap();
        assert_eq!(got["row"]["evidence"], a.firing[2].probe_output);
        // negative controls: a row that stopped firing is none, and a `|` moved between fields
        // names no row.
        let mut gone = key(&a.firing[2]);
        gone.what = "gone".into();
        let got = serde_json::to_value(row_of(&a, &gone)).unwrap();
        assert_eq!(got["row"], serde_json::Value::Null);
        a.firing[0].what = Shown::note("a|b");
        a.firing[0].location = "c".into();
        let mut moved = key(&a.firing[0]);
        (moved.what, moved.place) = ("a".into(), "b|c".into());
        let got = serde_json::to_value(row_of(&a, &moved)).unwrap();
        assert_eq!(got["row"], serde_json::Value::Null);
    }
}
