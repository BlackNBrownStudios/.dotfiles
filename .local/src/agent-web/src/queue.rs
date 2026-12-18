//! agent-queue's reads and writes for the Flow tab: the kept list, adding, cancelling and
//! re-ranking items. Flow's tables read the task list per stage (`tasks::stage`).
//!
//! agent-queue is the only writer of `~/.agent/queue` (design: `~/.config/agentctl/QUEUE.md`).
//! The list, add and bump go through `hub_core::queue`, which the hub TUI uses too. A backlog
//! row's verbs post to the board (`POST /api/board`), and an item's row actions go through
//! `/api/action`. Every call is plain arguments, never a shell, and
//! agent-queue's stderr comes back as the error the page shows.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::queue::{self as hub_queue, Candidates, Item, QueueRow, Stats};
use hub_core::session_actions::{Runner, System, Watched};
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::broadcast;

use crate::cache::{EventCache, Keep, ReadCache, Same};
use crate::{bad, failed, ApiResult, Shared};

/// How many days back, today included, the list reads finished items (a link to one opens it).
const DONE_DAYS: i64 = hub_queue::DONE_DAYS;
/// A queue change is an event, so this only bounds a read kept while the watcher is down.
const QUEUE_SECS: u64 = 60;
pub(crate) const KINDS: [&str; 1] = ["queue"];
/// The list and the stats each took 3 to 4 s at the median on razer, and a queue write lands
/// about every 17 s there, several events apiece: four times the read (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const QUEUE_EVERY: Duration = Duration::from_secs(15);

type Read<T> = Result<T, String>;

/// Every agent-queue read the pages make, kept until the queue changes. Home, the pipeline
/// line, this tab's list, the sessions table and its stats each ran agent-queue (one to four
/// seconds apiece on a loaded machine) on every queue event, once per open page. Now one list
/// read, every active item and each finished in the last `DONE_DAYS` days, is filtered in this
/// process for today's list, the tab's and the active items, so none runs its own. `stats` stays
/// a read of its own, because its medians and rates are agent-queue's to compute. A failed read
/// is shown and not kept. Under this event cache, `hub_core::queue::Memo` keeps the two runs
/// until the store or a board sheet moves, which every other view in this process reads too, so
/// an event that changed nothing agent-queue lists (a log line, a touch) runs neither again.
pub struct Cache {
    /// `list --state all --since <the oldest day the tab shows>`, kept for that day, so a new
    /// day reads again.
    list: EventCache<Read<Vec<Item>>, QUEUE_SECS, String>,
    stats: EventCache<Read<Stats>, QUEUE_SECS>,
    /// `list --state all` from the first day, Log > Work's superset (`ever`).
    ever: EventCache<Read<Vec<Item>>, QUEUE_SECS>,
    /// The History fold opened last, kept for its slug (`history`).
    history: EventCache<Read<hub_core::item_history::History>, QUEUE_SECS, String>,
}

impl Cache {
    /// Its list, stats and all-history list, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> [&dyn Keep; 3] {
        [&self.list, &self.stats, &self.ever]
    }

    pub fn new(events: &broadcast::Sender<String>) -> Self {
        Cache {
            list: EventCache::new(events.subscribe(), &KINDS, "queue").at_most_every(QUEUE_EVERY),
            stats: EventCache::new(events.subscribe(), &KINDS, "queue-stats")
                .at_most_every(QUEUE_EVERY),
            ever: EventCache::new(events.subscribe(), &KINDS, "queue-ever")
                .at_most_every(QUEUE_EVERY),
            history: EventCache::new(events.subscribe(), &HISTORY_KINDS, "item-history"),
        }
    }

    /// Every item of any state, finished history included, what Log > Work narrows by its day
    /// window. A failed read is answered and read again on the next request. `warm::rest` fills it.
    pub async fn ever(&self) -> Arc<Read<Vec<Item>>> {
        let read = || hub_queue::list_since(&System, "all", "2000-01-01");
        self.ever
            .get_if((), read, Result::is_ok)
            .await
            .unwrap_or_else(|e| Arc::new(Err(e)))
    }

    async fn stats(&self) -> Kept<Stats> {
        let r = self
            .stats
            .get_if((), || hub_queue::stats(&System), Result::is_ok);
        r.await
    }

    /// The kept list, read once for every view of it. A new day is a new key, so a new read.
    async fn list(&self) -> Kept<Vec<Item>> {
        let since = hub_queue::days_ago(DONE_DAYS - 1);
        let key = since.clone();
        let read = move || hub_queue::list_since(&System, "all", &since);
        self.list.get_if(key, read, Result::is_ok).await
    }

    /// What `pick` takes from the kept list.
    async fn pick(&self, pick: impl FnOnce(&[Item]) -> Vec<Item>) -> Read<Vec<Item>> {
        let got = self.list().await?;
        match &*got {
            Ok(items) => Ok(pick(items)),
            Err(e) => Err(e.clone()),
        }
    }

    /// Every active item and today's finished ones, what `agent-queue list --state all` prints.
    async fn all(&self) -> Read<Vec<Item>> {
        let today = hub_queue::days_ago(0);
        self.pick(move |items| hub_queue::done_since(items, &today))
            .await
    }

    /// The items the release graph joins on, with no stats read, and why there are none when
    /// agent-queue failed (`hub_core::actions::queue_items`'s shape).
    pub async fn items(&self) -> (Vec<Item>, Option<String>) {
        match self.all().await {
            Ok(items) => (items, None),
            Err(e) => (vec![], Some(format!("agent-queue list: {e}"))),
        }
    }

    /// `all` as `session_table::feed_from` takes it.
    pub(crate) async fn feed_items(&self) -> Read<Vec<Item>> {
        self.all().await
    }

    /// The queued, running and review items, what `agent-queue list --state active`
    /// prints; none when agent-queue failed, as a session's items are then simply not offered.
    pub(crate) async fn active(&self) -> Vec<Item> {
        self.pick(hub_queue::active).await.unwrap_or_default()
    }

    /// `hub_queue::Queue::read` with no flow verdict, as Home and the pipeline line draw it; the
    /// cards add theirs (`verdict`).
    pub async fn queue(&self) -> hub_queue::Queue {
        self.reads().await.queue()
    }

    /// The two kept reads `queue` is built from, for a view kept on their identity (`Reads::key`).
    pub(crate) async fn reads(&self) -> Reads {
        let (list, stats) = tokio::join!(self.list(), self.stats());
        Reads { list, stats }
    }

    /// Every item active or finished since `DONE_DAYS` ago, the tab's list.
    pub(crate) async fn recent(&self) -> Read<Vec<Item>> {
        self.pick(<[Item]>::to_vec).await
    }

    /// After a write from this page or the board (a start queues an item), so its own refresh
    /// shows it.
    pub(crate) fn clear(&self) {
        self.list.clear();
        self.stats.clear();
        self.history.clear();
        crate::epics::clear();
    }

    /// One item's history, kept for its slug until the queue or a day log moves.
    async fn history(&self, slug: String) -> Read<hub_core::item_history::History> {
        let s = slug.clone();
        let read = move || hub_core::item_history::read(&System, &s);
        let got = self.history.get_if(slug, read, Result::is_ok).await?;
        (*got).clone()
    }
}

/// A read as its cache keeps it: the outer Err is a read that panicked, the inner one agent-queue's.
type Kept<T> = Result<Arc<Read<T>>, String>;

/// The queue's list and stats reads, each the `Arc` its cache keeps.
#[derive(Clone)]
pub(crate) struct Reads {
    list: Kept<Vec<Item>>,
    stats: Kept<Stats>,
}

/// Each read by identity, the part of a view's key the queue adds (`cache::Same`).
pub(crate) type ReadsKey = (
    Result<Same<Read<Vec<Item>>>, String>,
    Result<Same<Read<Stats>>, String>,
);

impl Reads {
    pub(crate) fn key(&self) -> ReadsKey {
        (Same::of_read(&self.list), Same::of_read(&self.stats))
    }

    /// The list's items, every active one and today's finished ones (`Cache::all`).
    pub(crate) fn items(&self) -> Read<Vec<Item>> {
        let today = hub_queue::days_ago(0);
        let list = self.list.as_ref().map_err(Clone::clone)?;
        match &**list {
            Ok(items) => Ok(hub_queue::done_since(items, &today)),
            Err(e) => Err(e.clone()),
        }
    }

    /// `hub_queue::Queue::read` with no flow verdict (`Cache::queue`).
    pub(crate) fn queue(&self) -> hub_queue::Queue {
        let stats = self.stats.as_ref().map_err(Clone::clone);
        let stats = stats.and_then(|s| (**s).clone());
        hub_queue::Queue::from_reads(self.items(), stats)
    }
}

/// A history is the item's chain events (`notes log --item`), written with its queue moves and
/// the day log.
const HISTORY_KINDS: [&str; 2] = ["queue", "log"];

/// The flow verdict now, off the async workers and beside the items' read (a Prometheus call); a
/// read that died says so in its one line, so the items still show. The tab and the Queue card read it.
pub(crate) async fn verdict() -> hub_core::queue_verdict::Verdict {
    (*kept_verdict().await).clone()
}

/// `verdict` as its cache keeps it, for a view kept on its identity (the cards).
pub(crate) async fn kept_verdict() -> Arc<hub_core::queue_verdict::Verdict> {
    let read = crate::cache::off(|| {
        hub_core::queue_verdict::Verdict::read(chrono::Utc::now().timestamp())
    });
    match VERDICT.get_if((), read, |v| v.error.is_none()).await {
        Ok(v) => v,
        Err(e) => Arc::new(hub_core::queue_verdict::Verdict {
            error: Some(hub_core::display::Shown::note(&format!(
                "the verdict read died: {e}"
            ))),
            ..Default::default()
        }),
    }
}

/// The verdict, kept about one Prometheus scrape: the Queue card and the tab each read it on
/// every refresh. A read that failed is shown and read again on the next request.
static VERDICT: ReadCache<hub_core::queue_verdict::Verdict, VERDICT_SECS> =
    ReadCache::new("queue-verdict");
// mechanism: about one scrape interval, so a kept verdict is never more than one sample behind
const VERDICT_SECS: u64 = 30;

/// The queue's routes, the Needs you read of an item an ask holds (`need`) among them.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/queue", post(add))
        .route("/api/queue/bump", post(bump))
        .route("/api/queue/projects", get(projects))
        .route("/api/queue/history", get(history))
        .route("/api/home/need", get(need))
        .route("/api/tasks", get(crate::tasks::get))
        .route("/api/dispatch/now", get(crate::dispatch_now::get))
        .route("/api/tasks/work", get(crate::worklog::get))
        .route("/api/tasks/{stage}", get(crate::tasks::stage))
}

/// A table row: its item (`item_view`) plus `start` (its place in the start order, ready items
/// only), why a stuck row is (`state_word`, `stuck`, `state_why`: the title's second line) and the cells the row's own columns hold (`Row::val`, what a filter on them matches):
/// `waits_for`, `source`, `row_id`, `ci` (a review row's PR as the PR store has it, else its own session's PR CI state) and `ci_tone` (its hue,
/// `vocab::tone`).
pub(crate) fn row_view(r: &QueueRow, now: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    use hub_core::table::Row;
    let mut v = item_view(r.item, now);
    if let Some(n) = r.start {
        v["start"] = n.into();
    }
    v["state_word"] = r.state_word().into();
    if r.stuck() {
        v["stuck"] = true.into();
    }
    if let Some(why) = r.state_why() {
        v["state_why"] = why.into();
    }
    for (key, col) in [
        ("waits_for", "hold"),
        ("source", "from"),
        ("row_id", "row"),
        ("ci", "ci"),
    ] {
        if let Some(t) = r.val(col).shown() {
            v[key] = t.into();
        }
    }
    if let Some(l) = r
        .val("ci")
        .shown()
        .and_then(|c| hub_core::vocab::tone(&[], &c))
    {
        v["ci_tone"] = serde_json::to_value(l).unwrap_or_default();
    }
    v
}

/// The item as agent-queue printed it plus what a row shows: `harness` (`Item::harness_label`,
/// `claude` when the item names no agent), `cost` (dollars, absent when unknown), the PR's
/// label and link, `pr_merged` (the merge was recorded), `unproven`, `links` (what it names, each
/// to its page: `Item::links`), its `timing` now
/// (`Item::timing`), so the page does no duration math, and its `timeline`.
fn item_view(i: &Item, now: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    let mut v = serde_json::to_value(i).unwrap_or_default();
    v["timing"] = serde_json::to_value(i.timing(now)).unwrap_or_default();
    v["timeline"] = serde_json::to_value(i.timeline()).unwrap_or_default();
    v["harness"] = i.harness_label().into();
    if let Some(c) = i.cost() {
        v["cost"] = c.into();
        v["cost_label"] = agent_core::fmt::usd(c).into();
    }
    if let Some(repo) = i.repo() {
        v["repo"] = repo.into();
    }
    if let Some((label, url)) = i.pr_link() {
        v["pr_label"] = label.into();
        v["pr_url"] = url.into();
        v["pr_merged"] = i.merged().into();
    }
    if i.unproven() {
        v["unproven"] = true.into();
    }
    v["links"] = serde_json::to_value(i.links()).unwrap_or_default();
    v
}

/// The snapshot stays the same until fleet-dispatch rewrites it, so a read is kept by `snapshot_key`;
/// this only bounds how long one is kept at all. The kept parse holds the raw write time and
/// `as_of` is worded per answer, so it names the day once the snapshot is old.
const CANDIDATES_SECS: u64 = 3600;
pub(crate) static CANDIDATES: ReadCache<Candidates, CANDIDATES_SECS, Option<(SystemTime, u64)>> =
    ReadCache::new("queue-candidates");

/// fleet-dispatch's snapshot through hub-core, parsed once per write (it runs to megabytes) and
/// shared by the counts and the rows. A file that cannot be read is a 502 with hub-core's words;
/// a parse task that died is a 500.
pub async fn read_candidates() -> ApiResult<Arc<Candidates>> {
    let path = hub_core::boards::candidates_file();
    let at = hub_queue::snapshot_key(&path);
    let read = async move {
        tokio::task::spawn_blocking(move || hub_queue::candidates(&path))
            .await
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
    };
    CANDIDATES.get(at, read).await
}

#[derive(Deserialize)]
pub struct SlugQuery {
    slug: String,
}

/// One item's history (hub-core `item_history`), read when its row's History fold opens.
pub async fn history(
    State(s): State<Shared>,
    Query(q): Query<SlugQuery>,
) -> ApiResult<Json<hub_core::item_history::History>> {
    if !hub_queue::is_slug(&q.slug) {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            format!("not a queue slug: {}", q.slug),
        ));
    }
    s.queue
        .history(q.slug)
        .await
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The Needs you rows that stand for one queue item (`Home::needs_for`), empty when none does: an
/// opened item an ask holds draws a card for each, so it answers and parks through the same routes as
/// Home, from the one list. Home is built from its cached reads, as `/api/home` builds it.
pub async fn need(
    State(s): State<Shared>,
    Query(q): Query<SlugQuery>,
) -> ApiResult<Json<Vec<serde_json::Value>>> {
    if !hub_queue::is_slug(&q.slug) {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            format!("not a queue slug: {}", q.slug),
        ));
    }
    crate::home_read(&s)
        .await
        .map(|h| Json(h.needs_for(&q.slug)))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// One hub-core action off the async workers, run through `System`: hub-core checks the input and
/// runs the CLI, and what the CLI says on failure is the answer. Its status is the failure's kind
/// (`crate::failed`), which the runner under `f` keeps (`Watched`): words hub-core says before any
/// command failed are a refusal.
pub async fn act(
    f: impl FnOnce(&dyn Runner) -> Result<String, String> + Send + 'static,
) -> ApiResult<StatusCode> {
    act_as(f).await.map(|_| StatusCode::NO_CONTENT)
}

/// [`act`] for an action that answers with a value (a write that returns the row it changed).
pub async fn act_as<T: Send + 'static>(
    f: impl FnOnce(&dyn Runner) -> Result<T, String> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(move || {
        let watched = Watched::new(&System);
        f(&watched).map_err(|e| watched.failure(e))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(failed)
}

/// Queue a task; an urgent or high plan item starts its session at once (agent-queue does that, not this).
pub async fn add(
    State(s): State<Shared>,
    Json(b): Json<hub_queue::Add>,
) -> ApiResult<Json<serde_json::Value>> {
    // A refusal is the request's fault; agent-queue failing to run is the server's.
    hub_queue::add_argv(&b).map_err(|e| bad(StatusCode::BAD_REQUEST, e))?;
    let out = tokio::task::spawn_blocking(move || {
        let watched = Watched::new(&System);
        hub_queue::add(&watched, &b).map_err(|e| watched.failure(e))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(failed)?;
    s.queue.clear();
    let out = out.trim().to_string();
    let slug = added_slug(&out);
    let item = match slug {
        Some(slug) => shown(slug.to_string()).await,
        None => None,
    };
    Ok(Json(
        serde_json::json!({ "out": out, "slug": slug, "item": item }),
    ))
}

/// The slug an add printed: agent-queue's first line is `<state> <slug> -> <where>` (`held` for an
/// add the board took). None for any other shape, so nothing is guessed.
fn added_slug(out: &str) -> Option<&str> {
    let words: Vec<&str> = out.lines().next()?.split_whitespace().collect();
    match words[..] {
        [_, slug, "->", ..] if hub_queue::is_slug(slug) => Some(slug),
        _ => None,
    }
}

/// The item as agent-queue holds it now (`agent-queue show --json`, about 0.1 s), what a write
/// answers with so the page puts it in its list without a re-read; None when it cannot be shown.
pub(crate) async fn shown(slug: String) -> Option<serde_json::Value> {
    if !hub_queue::is_slug(&slug) {
        return None;
    }
    let item = crate::cache::off(move || hub_queue::show(&System, &slug)).await;
    let item = item.ok()?.ok()?;
    Some(item_view(&item, chrono::Utc::now()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlugBody {
    slug: String,
    #[serde(default)]
    priority: String,
}

/// A priority move, answered with the item as it is now (`shown`): `{slug, item}`.
pub async fn bump(
    State(s): State<Shared>,
    Json(b): Json<SlugBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let slug = b.slug.clone();
    act(move |r| hub_queue::bump(r, &b.slug, &b.priority)).await?;
    s.queue.clear();
    let item = shown(slug.clone()).await;
    Ok(Json(serde_json::json!({ "slug": slug, "item": item })))
}

/// The projects a task may be queued for: the names in project-map.json, which is also what
/// agent-queue checks `--project` against, less the work projects this machine does not list
/// and the drafts of the Projects tab's cached cards. A failed card read hides no draft rather
/// than every project; the Projects tab shows that error.
pub async fn projects() -> Json<Vec<String>> {
    let drafts = crate::projects::kept().await.map_or_else(
        |_| Vec::new(),
        |p| hub_core::projects::draft_names(&p.cards),
    );
    let names =
        tokio::task::spawn_blocking(move || hub_core::projects::queueable_here(&System, &drafts));
    Json(names.await.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Reads {
        /// Reads a test hands a view that joins the queue, as `Cache::reads` would.
        pub(crate) fn of(list: Kept<Vec<Item>>, stats: Kept<Stats>) -> Reads {
            Reads { list, stats }
        }
    }

    /// The reads that run `agent-queue` (seconds apiece on a loaded machine) live only here, so a
    /// tab reads `Cache` and never waits on the CLI. `/api/board` once called
    /// `sheet_view::feed`, which runs `agent-queue list` and `stats` per request: 4 to 19 s.
    /// The hub-core calls that run `agent-queue list` or `stats`, under any `use` alias
    /// (`hub_queue::list(` and `hub_core::queue::list(` both hold `queue::list(`).
    const RUNS_AGENT_QUEUE: [&str; 9] = [
        "Queue::read(",
        "sheet_view::feed(",
        "queue::list(",
        "queue::list_since(",
        "queue::stats(",
        "queue::list_and_stats(",
        "queue_items(",
        "actions::read(",
        "session_table::feed(",
    ];

    fn runs_agent_queue(text: &str) -> Vec<&'static str> {
        RUNS_AGENT_QUEUE
            .into_iter()
            .filter(|b| text.contains(b))
            .collect()
    }

    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn only_this_cache_runs_agent_queue_reads() {
        let mut files = Vec::new();
        rust_files(
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut files,
        );
        assert!(files.len() > 10, "the scan found the sources: {files:?}");
        let found: Vec<String> = files
            .iter()
            .filter(|p| !p.ends_with("src/queue.rs"))
            .flat_map(|p| {
                let text = std::fs::read_to_string(p).unwrap();
                let hits = runs_agent_queue(&text);
                hits.into_iter()
                    .map(move |b| format!("{}: {b}", p.display()))
            })
            .collect();
        assert!(
            found.is_empty(),
            "read through queue::Cache instead: {found:?}"
        );
        // Negative control: the two calls that once ran it per read are seen, aliased or not.
        let old_board = "hub_core::sheet_view::feed(&System).map(|f| shown(&f, &q))";
        assert_eq!(runs_agent_queue(old_board), ["sheet_view::feed("]);
        assert_eq!(
            runs_agent_queue("hub_core::actions::read(now - span)"),
            ["actions::read("]
        );
        assert!(runs_agent_queue("sheet_view::feed_with(&System, &queue)").is_empty());
        // The sessions table once ran its own list through `feed`.
        assert_eq!(
            runs_agent_queue("session_table::feed(&System, &registry)"),
            ["session_table::feed("]
        );
        assert!(runs_agent_queue("session_table::feed_from(&r, items, ended)").is_empty());
    }

    #[test]
    fn an_add_answers_the_slug_it_printed_and_guesses_none() {
        assert_eq!(
            added_slug("queued ar-12 -> /q/ar-12.md\nstarted"),
            Some("ar-12")
        );
        assert_eq!(added_slug("held ar-9 -> agent:ar-3 (#4)"), Some("ar-9"));
        assert_eq!(added_slug("queued"), None);
        assert_eq!(added_slug("agent-queue: x waits its turn"), None);
        assert_eq!(added_slug(""), None);
    }

    #[test]
    fn a_row_view_adds_cost_pr_flag_and_the_days_total() {
        let items = hub_queue::parse(concat!(
            r#"{"slug":"a","state":"done","status":"ok","outcome":"landed","pr":"o/r#7","merged":"abc","cost_usd":"6.1","started":"2026-11-06T11:00:00Z","finished":"2026-11-06T12:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"b","state":"done","status":"ok","outcome":"no-pr","cost_usd":"0","finished":"2026-11-06T12:05:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"c","state":"queued","agent":"codex","model":"sol","task":"t"}"#,
            "\n",
        ));
        let [a, b, c] = [0, 1, 2].map(|n| item_view(&items[n], chrono::Utc::now()));
        assert_eq!(
            (a["cost"].as_f64(), a["cost_label"].as_str()),
            (Some(6.1), Some("$6.10"))
        );
        assert_eq!(
            (a["pr_label"].as_str(), a["pr_merged"].as_bool()),
            (Some("r#7"), Some(true))
        );
        assert_eq!(a["pr_url"], "https://github.com/o/r/pull/7");
        assert_eq!(a["merged"], "abc", "the ledger's own key is left alone");
        assert_eq!(a["timing"]["run"], 60, "the page renders hub-core's timing");
        assert!(b["timing"]["run"].is_null(), "no started, no run");
        assert!(a.get("unproven").is_none());
        assert_eq!(b["unproven"], true, "no PR and no report");
        assert!(b.get("cost").is_none(), "a ledger 0 is not a price");
        assert!(c.get("day").is_none() && c.get("unproven").is_none());
        assert_eq!(
            (a["harness"].as_str(), c["harness"].as_str()),
            (Some("claude"), Some("codex sol"))
        );
    }

    #[test]
    fn a_row_view_carries_hub_cores_timeline() {
        let items = hub_queue::parse(
            r#"{"slug":"a","state":"done","queued":"2026-11-06T09:00:00Z","started":"2026-11-06T09:14:00Z","merged":"abc123","task":"t"}"#,
        );
        let v = item_view(&items[0], chrono::Utc::now());
        assert_eq!(v["timeline"][1]["step"], "started");
        assert_eq!(v["timeline"][1]["gap_min"], 14);
        assert_eq!(v["timeline"][2]["sha"], "abc123");
    }
}
