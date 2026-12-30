//! The Alerts tab: what is firing, who owns its fix, what fired lately and every watch, from
//! `hub_core::alerts`, the reader the hub TUI's Alerts tab uses, sent as the page
//! `hub_core::alerts::page` describes (each table filtered, sorted and paged by its view keys), so
//! `static/page.js` only draws it.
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
//! An opened firing row (the `sel` key) is drawn in the body: its words, its probe output and a
//! rule's alerts (one Alertmanager rule had 257). A test holds the body under 100 KB.

use axum::extract::{Query, State};
use axum::Json;
use hub_core::alerts::{self, page, Alert, Alerts, Pending};
use hub_core::display::Shown;
use hub_core::infra::Infra;
use hub_core::reds::{self, Reds};
use hub_core::session_actions::System;
use hub_core::settings_live::{self, QuarantineReq, UnquarantineReq, WatchReq};
use serde::Serialize;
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

/// The tab: its level and strip for the header the web tab draws itself, the errors, the lengths a
/// watch's quarantine may take, and the page as `hub_core::alerts::page` describes it, each table
/// the view its keys ask for.
#[derive(Serialize)]
struct Body<'a> {
    at: i64,
    #[serde(flatten, serialize_with = "hub_core::home::toned")]
    level: hub_core::home::Level,
    counts: &'a alerts::Counts,
    strip: &'a std::collections::BTreeMap<&'static str, usize>,
    errors: Vec<Shown>,
    /// The lengths a watch's quarantine may take, in hours.
    quarantine_hours: &'static [u32],
    page: Vec<hub_core::view::Section>,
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
}

/// The tab's list and Watches' pause and quarantine (Settings' until
/// 2026-12-18), each checked by `settings_live` against every watch now.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/alerts", axum::routing::get(list))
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

/// The body of `a` with `pending` beside it (a failed `agent-notify pending` is an error line and
/// the ntfy line's no data), each table's rows the view `q` keeps.
fn render(
    a: &Alerts,
    pending: Result<&Vec<Pending>, &String>,
    q: &HashMap<String, String>,
) -> String {
    let err = pending.err().map(String::as_str);
    let o = page::Opts::of(q, pending.map(Vec::as_slice).map_err(String::as_str), now());
    serde_json::to_string(&Body {
        at: a.at,
        level: a.level,
        counts: &a.counts,
        strip: &a.strip,
        errors: [&a.errors[..], &Shown::notes(err)].concat(),
        quarantine_hours: &hub_core::settings_live::QUARANTINE_HOURS,
        page: page::page_of(a, &o, hub_core::layout::sections("alerts")),
    })
    .unwrap_or_else(|e| failed(&["rows"], e.to_string()))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    /// The most a list read may send (`a_realistic_tab_is_under_its_cap_and_still_draws_every_table`).
    const BODY_MAX: usize = 100_000;
    use super::*;
    use hub_core::actions::Action;
    use hub_core::fleet::runner::Watch;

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

    /// The body of `a` as `q` views it, parsed.
    fn body(a: &Alerts, pending: Result<&Vec<Pending>, &String>, q: &[(&str, &str)]) -> Value {
        serde_json::from_str(&render(a, pending, &query(q))).unwrap()
    }

    /// The table `id` anywhere in the body's page.
    fn table<'v>(v: &'v Value, id: &str) -> Option<&'v Value> {
        v["page"].as_array()?.iter().find_map(|s| {
            s["parts"]
                .as_array()?
                .iter()
                .find(|p| p["kind"] == "table" && p["id"] == id)
        })
    }

    fn rows(v: &Value, id: &str) -> usize {
        table(v, id).map_or(0, |t| t["rows"].as_array().unwrap().len())
    }

    #[test]
    fn a_spool_that_could_not_be_listed_is_an_error_line_and_no_table() {
        let down = "agent-notify: not found".to_string();
        let v = body(&Alerts::default(), Err(&down), &[]);
        assert_eq!(v["errors"][0]["text"], serde_json::json!(down));
        assert!(table(&v, "al-p").is_none(), "no pending table: {v}");
        let health = &v["page"][0];
        assert_eq!(health["id"], "health");
        assert_eq!(
            health["parts"][0]["runs"][0]["text"]["text"],
            "ntfy no data"
        );
        // negative control: a spool that was listed is no error.
        let v = body(&Alerts::default(), Ok(&vec![]), &[]);
        assert_eq!(v["errors"], serde_json::json!([]));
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
        let text = render(&a, Ok(&vec![]), &query(&[]));
        assert!(text.len() < BODY_MAX, "the list sends {} bytes", text.len());
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(rows(&v, "al"), 47, "every firing row");
        assert_eq!(rows(&v, "al-w"), 132, "every watch");
        assert_eq!(rows(&v, "al-h"), 50, "the history");
        assert_eq!(rows(&v, "al-pages"), 0, "no row is open");
        // negative control: the rows whole are past the cap on their own.
        let whole = serde_json::to_string(&a.firing).unwrap();
        assert!(
            whole.len() > BODY_MAX,
            "the fixture is as big as razer's: {}",
            whole.len()
        );
    }

    #[test]
    fn the_sel_key_opens_its_row_and_one_that_stopped_firing_opens_none() {
        let a = razer();
        let rule = page::key(&a.firing[0]);
        let text = render(&a, Ok(&vec![]), &query(&[("sel", &rule)]));
        assert!(
            text.len() < BODY_MAX,
            "an opened rule sends {} bytes",
            text.len()
        );
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(rows(&v, "al-pages"), 257, "the rule's alerts");
        let one = page::key(&a.firing[2]);
        let text = render(&a, Ok(&vec![]), &query(&[("sel", &one)]));
        assert!(text.contains("probe said no"), "its probe output");
        // negative control: a key that names no row opens nothing.
        let text = render(&a, Ok(&vec![]), &query(&[("sel", "sentinel|gone|")]));
        assert!(!text.contains("probe said no") && !text.contains("al-pages"));
    }
}
