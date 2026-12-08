//! The Flow tab: agent-queue's items as one table (`render`), and adding, cancelling and re-ranking them.
//!
//! agent-queue is the only writer of `~/.agent/queue` (design: `~/.config/agentctl/QUEUE.md`).
//! The list, add and bump go through `hub_core::queue`, which the hub TUI uses too.
//! The Candidates, the agent backlog's panel, are hub-core's `candidates` on the shared table under
//! its own key prefix; its row verbs post to the board (`POST /api/board`), and an item's row
//! actions go through `/api/action`. Every call is plain arguments, never a shell, and
//! agent-queue's stderr comes back as the error the page shows.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::layout;
use hub_core::queue::{self as hub_queue, Candidate, Candidates, Item, QueueRow, Stats};
use hub_core::session_actions::{Runner, System, Watched};
use hub_core::table::{self, View};
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::broadcast;

use crate::cache::{EventCache, ReadCache};
use crate::{bad, failed, ApiResult, Shared};

/// How many days back, today included, the list reads finished items (a link to one opens it).
const DONE_DAYS: i64 = hub_queue::DONE_DAYS;
/// A queue change is an event, so this only bounds a read kept while the watcher is down.
const QUEUE_SECS: u64 = 60;
const KINDS: [&str; 1] = ["queue"];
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
    /// The History fold opened last, kept for its slug (`history`).
    history: EventCache<Read<hub_core::item_history::History>, QUEUE_SECS, String>,
}

impl Cache {
    /// Its kept list and stats survive a restart (`cache/kept.rs`).
    pub fn keep_across_restarts(&self) {
        self.list.keep_across_restarts();
        self.stats.keep_across_restarts();
    }

    pub fn new(events: &broadcast::Sender<String>) -> Self {
        Cache {
            list: EventCache::new(events.subscribe(), &KINDS, "queue").at_most_every(QUEUE_EVERY),
            stats: EventCache::new(events.subscribe(), &KINDS, "queue-stats")
                .at_most_every(QUEUE_EVERY),
            history: EventCache::new(events.subscribe(), &HISTORY_KINDS, "item-history"),
        }
    }

    async fn stats(&self) -> Read<Stats> {
        let r = self
            .stats
            .get_if((), || hub_queue::stats(&System), Result::is_ok);
        r.await.and_then(|s| (*s).clone())
    }

    /// What `pick` takes from the kept list, which is read once for every view of it.
    async fn pick(&self, pick: impl FnOnce(&[Item]) -> Vec<Item>) -> Read<Vec<Item>> {
        let since = hub_queue::days_ago(DONE_DAYS - 1);
        let key = since.clone();
        let read = move || hub_queue::list_since(&System, "all", &since);
        let got = self.list.get_if(key, read, Result::is_ok).await?;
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

    /// The queued, running, waiting and review items, what `agent-queue list --state active`
    /// prints; none when agent-queue failed, as a session's items are then simply not offered.
    pub(crate) async fn active(&self) -> Vec<Item> {
        self.pick(hub_queue::active).await.unwrap_or_default()
    }

    /// `hub_queue::Queue::read` with no flow verdict, as Home and the pipeline line draw it; the
    /// cards add theirs (`verdict`).
    pub async fn queue(&self) -> hub_queue::Queue {
        let (all, stats) = tokio::join!(self.all(), self.stats());
        hub_queue::Queue::from_reads(all, stats)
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

/// A history is the item's chain events (`notes log --item`), written with its queue moves and
/// the day log.
const HISTORY_KINDS: [&str; 2] = ["queue", "log"];

/// The view over the list: the keys the page keeps in its URL (`#flow/state?s=ready&q=`): the
/// search, the picked state's chip (`s`: ready, running or on a PR, the rail's pick), its sort,
/// direction and page, `only` (the one filter on that state's rows: `stuck`, or `waiting`, the
/// running state's waiting part), and `sel`, an item a link opens: with no `pg`, the page that
/// holds it is the one served.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct QueueQuery {
    pub q: String,
    pub s: String,
    pub sort: String,
    pub dir: String,
    pub pg: String,
    pub only: String,
    pub sel: String,
}

/// The states whose items the Flow tab's one table lists, by their chip: the rail's up next,
/// running (its waiting part under `only=waiting`), on a PR and done today. The days before today
/// are Log's.
pub(crate) const PICKS: [&str; 4] = ["ready", "running", "on a PR", "done"];

/// The chip of the state an item is in: a waiting item is running's waiting part.
fn pick_of(state: hub_queue::State) -> &'static str {
    match state {
        hub_queue::State::Queued => "ready",
        hub_queue::State::Running | hub_queue::State::Waiting => "running",
        hub_queue::State::Review => "on a PR",
        hub_queue::State::Done => "done",
    }
}

/// The flow verdict now, off the async workers and beside the items' read (a Prometheus call); a
/// read that died says so in its one line, so the items still show. The tab and the Queue card read it.
pub(crate) async fn verdict() -> hub_core::queue_verdict::Verdict {
    let read = crate::cache::off(|| {
        hub_core::queue_verdict::Verdict::read(chrono::Utc::now().timestamp())
    });
    match VERDICT.get_if((), read, |v| v.error.is_none()).await {
        Ok(v) => (*v).clone(),
        Err(e) => hub_core::queue_verdict::Verdict {
            error: Some(format!("the verdict read died: {e}")),
            ..Default::default()
        },
    }
}

/// The verdict, kept about one Prometheus scrape: the Queue card and the tab each read it on
/// every refresh. A read that failed is shown and read again on the next request.
static VERDICT: ReadCache<hub_core::queue_verdict::Verdict, VERDICT_SECS> =
    ReadCache::new("queue-verdict");
// mechanism: about one scrape interval, so a kept verdict is never more than one sample behind
const VERDICT_SECS: u64 = 30;

/// The queue's routes, the Needs you read of a waiting item (`need`) among them.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/queue", get(list).post(add))
        .route("/api/queue/bump", post(bump))
        .route("/api/queue/projects", get(projects))
        .route("/api/queue/candidates", get(candidates))
        .route("/api/queue/history", get(history))
        .route("/api/home/need", get(need))
        .route("/api/tasks", get(crate::tasks::get))
        .route("/api/dispatch/now", get(crate::dispatch_now::get))
}

/// Every active item plus those finished in the last `DONE_DAYS` days, read through hub-core,
/// then filtered, sorted and paged by `hub_core::table` so the page only draws (`render`). The
/// flow verdict is not here: the Flow tab's rail draws each line under its node (`/api/flow`).
pub async fn list(
    State(s): State<Shared>,
    Query(q): Query<QueueQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let now = chrono::Utc::now();
    let items = s.queue.recent().await;
    let hq = hub_queue::Queue {
        items: items.map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?,
        ..Default::default()
    };
    Ok(Json(render(hq.items, &q, now)))
}

/// The picked state's rows (`state`, one of `PICKS`: the `s` asked, else the state of the item
/// `sel` names, else up next; an old `s=stuck` is running with `only=stuck`) under the shared
/// view, sorted stuck first and paged at `layout`'s `flow/state` size, with the controls that drew
/// them (`table`: the search and the project and priority dropdowns; the state is the rail's pick,
/// so no chips). `all` and `stuck` count the state's rows and its stuck ones under the search, and
/// on running `waiting` counts its waiting part (the `needs you` view's rows), for the
/// `[all N] [stuck M] [waiting K]` filter; `only` is the filter on (`Only::of`). `needs_you` counts
/// every waiting item whatever the view, for the tab's badge; `sel` is the item a link opened, from
/// any day (the done chip lists only today's), and a waiting one opens under running's waiting part.
fn render(
    items: Vec<Item>,
    q: &QueueQuery,
    now: chrono::DateTime<chrono::Utc>,
) -> serde_json::Value {
    let needs_you = items
        .iter()
        .filter(|i| i.state == hub_queue::State::Waiting)
        .count();
    let queue = hub_queue::Queue {
        items,
        sessions: hub_queue::sessions(&hub_core::boards::fleet_state(), now.timestamp()),
        ..Default::default()
    };
    let rows = queue.rows(now);
    let sel = rows
        .iter()
        .find(|r| !q.sel.is_empty() && r.item.slug == q.sel);
    let sel_view = sel.map(|r| row_view(r, now));
    let old_stuck = q.s.eq_ignore_ascii_case("stuck");
    let state = state_of(q, old_stuck, sel);
    let only = Only::of(q, old_stuck, state, sel);
    let view = View::new::<QueueRow>(&q.q, state, &q.sort, &q.dir);
    let (mut shown, mut table) = view.summary(&rows);
    let stuck = shown.iter().filter(|r| r.stuck()).count();
    let all = shown.len();
    // Running's waiting part: the rows waiting on the human, under the same search and sort.
    let waits = (state == "running")
        .then(|| View::new::<QueueRow>(&q.q, "needs you", &q.sort, &q.dir).apply(&rows));
    let waiting = waits.as_ref().map(Vec::len);
    match only {
        Only::All => {}
        Only::Stuck => shown.retain(|r| r.stuck()),
        Only::Waiting => shown = waits.unwrap_or_default(),
    }
    table.shown = shown.len();
    table.states.clear();
    table.legend = None;
    table.links = table::links(&shown);
    let per = layout::page_rows(&format!("flow/{}", hub_core::flow::STATE_TABLE));
    let page = q.pg.parse().unwrap_or_else(|_| {
        let at = shown
            .iter()
            .position(|r| !q.sel.is_empty() && r.item.slug == q.sel);
        at.map_or(1, |at| at / per + 1)
    });
    table::page(&mut shown, &mut table, page, per);
    serde_json::json!({
        "at": now.timestamp(),
        "state": state,
        "table": table,
        "items": shown.iter().map(|r| row_view(r, now)).collect::<Vec<_>>(),
        "all": all,
        "stuck": stuck,
        "waiting": waiting,
        "only": only.word(),
        "needs_you": needs_you,
        "sel": sel_view,
    })
}

/// The one filter on the picked state's rows, the page's `[all N] [stuck M] [waiting K]` tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Only {
    All,
    Stuck,
    Waiting,
}

impl Only {
    /// The `only` asked, where the state has that tile: stuck on any state but up next, which has
    /// no stuck rows; waiting on running alone. An old `s=stuck` is stuck, and with no `s` a link
    /// to a waiting item opens the waiting part it is in.
    fn of(q: &QueueQuery, old_stuck: bool, state: &str, sel: Option<&QueueRow<'_>>) -> Only {
        let sel_waits =
            q.s.trim().is_empty() && sel.is_some_and(|r| r.item.state == hub_queue::State::Waiting);
        match q.only.as_str() {
            _ if old_stuck => Only::Stuck,
            "stuck" if state != "ready" => Only::Stuck,
            "waiting" if state == "running" => Only::Waiting,
            _ if sel_waits => Only::Waiting,
            _ => Only::All,
        }
    }

    /// The word the URL and the page carry: "" for no filter.
    fn word(self) -> &'static str {
        match self {
            Only::All => "",
            Only::Stuck => "stuck",
            Only::Waiting => "waiting",
        }
    }
}

/// The state the table lists: the `s` asked, an old `s=stuck` as running, else the state of the
/// item `sel` names, else up next.
fn state_of(q: &QueueQuery, old_stuck: bool, sel: Option<&QueueRow<'_>>) -> &'static str {
    PICKS
        .into_iter()
        .find(|c| c.eq_ignore_ascii_case(q.s.trim()))
        .or_else(|| old_stuck.then_some("running"))
        .or_else(|| sel.map(|r| pick_of(r.item.state)))
        .unwrap_or("ready")
}

/// A table row: its item (`item_view`) plus `start` (its place in the start order, ready items
/// only), why a stuck row is (`state_word`, `stuck`, `state_why`: the title's second line) and the cells the row's own columns hold (`Row::val`, what a filter on them matches):
/// `waits_for`, `source`, `row_id`, `ci` (its own session's PR CI state) and `ci_tone` (its hue,
/// `vocab::tone`).
fn row_view(r: &QueueRow, now: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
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

/// One page of the rows the view keeps (`layout`'s `candidates` size; a search narrows on the
/// server), each with the title and start label hub-core words; the controls that drew them
/// (`table`), and the head's facts over every row.
fn candidates_view(
    c: &Candidates,
    q: &CandQuery,
    now: chrono::DateTime<chrono::Local>,
) -> serde_json::Value {
    let view = View::new::<Candidate>(&q.cq, &q.cs, &q.csort, &q.cdir);
    let (mut rows, mut table) = view.summary(&c.rows);
    let page = q.cpg.parse().unwrap_or(1);
    table::page(&mut rows, &mut table, page, layout::page_rows("candidates"));
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or_default();
            v["title"] = r.title().into();
            v["start_label"] = r.start_label().into();
            v
        })
        .collect();
    serde_json::json!({
        "rows": rows, "table": table, "auto": c.auto,
        "urgent_blocked": c.urgent_blocked, "uncovered": c.uncovered, "as_of": c.as_of(now),
    })
}

/// The snapshot stays the same until fleet-dispatch rewrites it, so a read is kept by `snapshot_key`;
/// this only bounds how long one is kept at all. The kept parse holds the raw write time and
/// `as_of` is worded per answer, so it names the day once the snapshot is old.
const CANDIDATES_SECS: u64 = 3600;
static CANDIDATES: ReadCache<Candidates, CANDIDATES_SECS, Option<(SystemTime, u64)>> =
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

/// The Candidates table's view keys, under its own prefix in the URL and the API (`cq`, `cs`,
/// `csort`, `cdir`, `cpg`), since the Flow table holds the plain ones.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CandQuery {
    pub cq: String,
    pub cs: String,
    pub csort: String,
    pub cdir: String,
    pub cpg: String,
}

/// The ranked board rows of fleet-dispatch's snapshot (`suggest --write`, each real pass), read
/// through hub-core and filtered and sorted by `hub_core::table`: the page reads them while the
/// rail's agent backlog is picked, and again when the snapshot changes.
pub async fn candidates(Query(q): Query<CandQuery>) -> ApiResult<Json<serde_json::Value>> {
    let c = read_candidates().await?;
    Ok(Json(candidates_view(&c, &q, chrono::Local::now())))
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
/// opened waiting item draws a card for each, so it answers and parks through the same routes as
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
    tokio::task::spawn_blocking(move || {
        let watched = Watched::new(&System);
        f(&watched).map_err(|e| watched.failure(e))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(|_| StatusCode::NO_CONTENT)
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

    /// A query string as the page sends it, the way axum's `Query` reads it.
    fn qs(text: &str) -> QueueQuery {
        let mut q = QueueQuery::default();
        for (k, v) in text.split('&').filter_map(|p| p.split_once('=')) {
            let v = v.replace("%20", " ");
            match k {
                "q" => q.q = v,
                "s" => q.s = v,
                "sort" => q.sort = v,
                "dir" => q.dir = v,
                "pg" => q.pg = v,
                "only" => q.only = v,
                "sel" => q.sel = v,
                _ => panic!("the page sends no {k}"),
            }
        }
        q
    }

    fn at(t: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(t)
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    /// The slugs of the one table's rows.
    fn slugs(v: &serde_json::Value) -> Vec<String> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["slug"].as_str().unwrap().to_string())
            .collect()
    }

    fn mixed() -> Vec<Item> {
        hub_queue::parse(concat!(
            r#"{"slug":"d1","state":"done","status":"ok","outcome":"landed","project":"dotfiles","finished":"2026-11-06T10:00:00Z","task":"fix(a): done"}"#,
            "\n",
            r#"{"slug":"c1","state":"done","status":"cancelled","project":"dotfiles","finished":"2026-11-06T10:30:00Z","task":"fix(a): dropped"}"#,
            "\n",
            r#"{"slug":"q1","state":"queued","project":"dotfiles","queued":"2026-11-06T09:00:00Z","task":"feat(b): up"}"#,
            "\n",
            r#"{"slug":"w1","state":"waiting","project":"playground","waiting":"2026-11-06T10:00:00Z","task":"fix(c): ask"}"#,
            "\n",
            r#"{"slug":"r1","state":"running","project":"dotfiles","started":"2026-11-06T09:30:00Z","task":"fix(d): run"}"#,
            "\n",
            r#"{"slug":"p1","state":"review","project":"dotfiles","started":"2026-11-06T08:30:00Z","pr":"o/r#4","task":"fix(e): pr"}"#,
        ))
    }

    #[test]
    fn the_list_is_one_table_of_the_picked_state_up_next_by_default() {
        let now = at("2026-11-06T12:00:00Z");
        let v = render(mixed(), &QueueQuery::default(), now);
        assert!(v.get("sections").is_none(), "one table, no sections");
        assert_eq!(
            (&v["state"], slugs(&v)),
            (&"ready".into(), vec!["q1".into()])
        );
        assert_eq!(v["items"][0]["start"], 1, "q1 starts first");
        for (s, want) in [("running", "r1"), ("on%20a%20PR", "p1"), ("RUNNING", "r1")] {
            let v = render(mixed(), &qs(&format!("s={s}")), now);
            assert_eq!(slugs(&v), [want], "{s}");
        }
        let run = render(mixed(), &qs("s=running"), now);
        assert!(
            run["items"][0]["start"].is_null(),
            "only a ready item has a place"
        );
        assert_eq!(
            run["items"][0]["timing"]["run"], 150,
            "the page draws hub-core's minutes"
        );
        assert_eq!(
            v["needs_you"], 1,
            "the badge counts waiting whatever the view"
        );
        // NEGATIVE CONTROL: a chip the table does not list (waiting is running's part, under
        // `only=waiting`) falls back to up next, never to an empty or a mixed table.
        for s in ["needs%20you", "all", "nonsense"] {
            let v = render(mixed(), &qs(&format!("s={s}")), now);
            assert_eq!(
                (&v["state"], slugs(&v)),
                (&"ready".into(), vec!["q1".into()]),
                "{s}"
            );
        }
        let none = render(vec![], &QueueQuery::default(), now);
        assert_eq!(none["table"]["shown"], 0);
        assert!(none["table"].get("pager").is_none());
        assert_eq!((&none["needs_you"], &none["stuck"]), (&0.into(), &0.into()));
    }

    #[test]
    fn the_bar_has_no_state_chips_and_the_old_counts_are_gone() {
        let v = render(mixed(), &QueueQuery::default(), at("2026-11-06T12:00:00Z"));
        // The state is the rail's pick: the bar keeps search and the dropdowns, no chips.
        assert!(v["table"]["states"].as_array().unwrap().is_empty());
        assert!(
            v["table"].get("legend").is_none(),
            "no chip, so no legend of chips"
        );
        let facets: Vec<&str> = v["table"]["facets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["key"].as_str().unwrap())
            .collect();
        assert_eq!(facets, ["project", "priority"]);
        for gone in [
            "done_today",
            "checks_today",
            "finished_at",
            "section_aliases",
        ] {
            assert!(v.get(gone).is_none(), "{gone}");
        }
    }

    #[test]
    fn the_stuck_filter_keeps_the_states_stuck_rows_and_counts_them_first() {
        let now = at("2026-11-06T12:00:00Z");
        // r-old ran past the stuck line with no session; r-new just started.
        let items = hub_queue::parse(concat!(
            r#"{"slug":"r-old","state":"running","project":"dotfiles","started":"2026-11-01T09:00:00Z","task":"fix: old"}"#,
            "\n",
            r#"{"slug":"r-new","state":"running","project":"dotfiles","started":"2026-11-06T11:59:00Z","task":"fix: new"}"#,
        ));
        let all = render(items.clone(), &qs("s=running"), now);
        let stuck: Vec<String> = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["stuck"] == true)
            .map(|i| i["slug"].as_str().unwrap().into())
            .collect();
        assert!(
            !stuck.contains(&"r-new".to_string()),
            "a minute's run is not stuck"
        );
        assert_eq!(
            all["stuck"],
            stuck.len(),
            "the chip counts what the filter keeps"
        );
        assert_eq!(all["table"]["shown"], 2);
        assert_eq!(all["only"], "");
        let on = render(items.clone(), &qs("s=running&only=stuck"), now);
        assert_eq!(slugs(&on), stuck);
        assert_eq!(
            (&on["table"]["shown"], &on["only"]),
            (&stuck.len().into(), &"stuck".into())
        );
        assert_eq!(
            (&on["stuck"], &on["all"]),
            (&all["stuck"], &2.into()),
            "the counts are taken before the filter"
        );
        // An old `#flow/stuck` link (`s=stuck`) is running with the filter on.
        let old = render(items, &qs("s=stuck"), now);
        assert_eq!(
            (&old["state"], &old["only"]),
            (&"running".into(), &"stuck".into())
        );
        assert_eq!(slugs(&old), stuck);
        // NEGATIVE CONTROL: up next draws no stuck tiles, so the filter cannot strand it empty.
        let ready = render(vec![], &qs("s=ready&only=stuck"), now);
        assert_eq!(ready["only"], "");
    }

    #[test]
    fn running_filters_to_its_waiting_part_and_a_waiting_item_opens_there() {
        let now = at("2026-11-06T12:00:00Z");
        let all = render(mixed(), &qs("s=running"), now);
        assert_eq!(
            slugs(&all),
            ["r1"],
            "ALL is the running rows, the rail's running count"
        );
        assert_eq!((&all["all"], &all["waiting"]), (&1.into(), &1.into()));
        let w = render(mixed(), &qs("s=running&only=waiting"), now);
        assert_eq!(slugs(&w), ["w1"]);
        assert_eq!(
            (&w["state"], &w["only"], &w["table"]["shown"]),
            (&"running".into(), &"waiting".into(), &1.into())
        );
        assert_eq!(w["all"], 1, "the counts are taken before the filter");
        // The search reaches the waiting part too.
        let none = render(
            mixed(),
            &qs("s=running&only=waiting&q=project:dotfiles"),
            now,
        );
        assert!(slugs(&none).is_empty());
        assert_eq!(none["waiting"], 0);
        // A link to a waiting item (`#flow/w1`) opens running's waiting part, where it is listed.
        let linked = render(mixed(), &qs("sel=w1"), now);
        assert_eq!(
            (&linked["state"], &linked["only"], slugs(&linked)),
            (&"running".into(), &"waiting".into(), vec!["w1".to_string()])
        );
        // NEGATIVE CONTROL: only running has a waiting part; another state keeps its own rows and
        // counts none, and a link that names its state keeps the filter it asked for.
        let pr = render(mixed(), &qs("s=on%20a%20PR&only=waiting"), now);
        assert_eq!(
            (&pr["only"], slugs(&pr)),
            (&"".into(), vec!["p1".to_string()])
        );
        assert!(pr["waiting"].is_null());
        let asked = render(mixed(), &qs("sel=w1&s=running"), now);
        assert_eq!(
            (&asked["only"], slugs(&asked)),
            (&"".into(), vec!["r1".to_string()])
        );
    }

    #[test]
    fn a_search_and_a_sort_reach_the_one_table() {
        let now = at("2026-11-06T12:00:00Z");
        let v = render(mixed(), &qs("q=project:playground"), now);
        assert!(
            slugs(&v).is_empty(),
            "w1 is running's waiting part, not up next's"
        );
        let items = hub_queue::parse(concat!(
            r#"{"slug":"a","state":"queued","project":"x","queued":"2026-11-06T09:00:00Z","task":"feat: a"}"#,
            "\n",
            r#"{"slug":"b","state":"queued","project":"y","queued":"2026-11-06T09:05:00Z","task":"feat: b"}"#,
            "\n",
            r#"{"slug":"r","state":"running","project":"y","started":"2026-11-06T09:05:00Z","task":"feat: r"}"#,
        ));
        let get = |text: &str| render(items.clone(), &qs(text), now);
        assert_eq!(slugs(&get("q=project:y")), ["b"]);
        assert_eq!(slugs(&get("sort=project&dir=desc")), ["b", "a"]);
        assert_eq!(slugs(&get("sort=project&dir=asc")), ["a", "b"]);
        assert_eq!(get("sort=project&dir=desc")["table"]["sort"], "project");
    }

    #[test]
    fn the_table_pages_at_its_layout_size_and_a_linked_item_opens_on_its_page() {
        let per = layout::page_rows("flow/state");
        let lines: Vec<String> = (0..per + 4)
            .map(|i| format!(r#"{{"slug":"q{i}","state":"queued","project":"dotfiles","queued":"2026-11-06T09:{:02}:00Z","task":"feat(b): up"}}"#, i % 60))
            .collect();
        let items = hub_queue::parse(&lines.join("\n"));
        let now = at("2026-11-06T12:00:00Z");
        let one = render(items.clone(), &QueueQuery::default(), now);
        assert_eq!(
            (slugs(&one).len(), &one["table"]["pager"]["page"]),
            (per, &1.into())
        );
        assert_eq!(one["table"]["shown"], per + 4, "the count is every page's");
        let first = slugs(&one)[0].clone();
        let get = |text: &str| render(items.clone(), &qs(text), now);
        let v = get("pg=2");
        assert_eq!(
            (slugs(&v).len(), &v["table"]["pager"]["page"]),
            (4, &2.into())
        );
        let tail = slugs(&v)[3].clone();
        let v = get(&format!("sel={tail}"));
        assert_eq!(v["table"]["pager"]["page"], 2, "the page that holds it");
        assert!(slugs(&v).contains(&tail));
        assert_eq!(v["sel"]["slug"], tail.as_str());
        assert_eq!(
            get(&format!("sel={tail}&pg=1"))["table"]["pager"]["page"],
            1,
            "a page asked for wins"
        );
        assert_eq!(get(&format!("sel={first}"))["table"]["pager"]["page"], 1);
    }

    #[test]
    fn a_linked_item_picks_its_state_and_done_lists_only_what_finished_today() {
        let now = at("2026-11-06T12:00:00Z");
        let v = render(mixed(), &qs("sel=p1"), now);
        assert_eq!(
            (&v["state"], slugs(&v)),
            (&"on a PR".into(), vec!["p1".into()])
        );
        assert_eq!(
            render(mixed(), &qs("sel=p1&s=running"), now)["state"],
            "running",
            "a state asked for wins"
        );
        let v = render(mixed(), &qs("sel=d1"), now);
        assert_eq!(
            (&v["sel"]["slug"], &v["sel"]["state"]),
            (&"d1".into(), &"done".into())
        );
        assert_eq!(v["state"], "done");
        let mut today = slugs(&v);
        today.sort();
        assert_eq!(today, ["c1", "d1"]);
        // NEGATIVE CONTROL: an item finished two days ago is Log's, not done today's; a link to
        // it still comes back as sel.
        let mut items = mixed();
        items.extend(hub_queue::parse(
            r#"{"slug":"old","state":"done","status":"ok","project":"dotfiles","finished":"2026-11-04T10:00:00Z","task":"fix(o): old"}"#,
        ));
        let v = render(items, &qs("sel=old"), now);
        assert_eq!(
            (&v["state"], &v["sel"]["slug"]),
            (&"done".into(), &"old".into())
        );
        assert!(!slugs(&v).contains(&"old".to_string()));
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

    #[test]
    fn candidates_carry_the_counts_and_each_rows_title_and_label() {
        let c = hub_queue::parse_candidates(concat!(
            r##"{"key":"k-0","text":"- [ ] row 0 #high <!-- id:k-0 -->","auto":true,"verdict":"dispatch"}"##,
            "\n",
            r##"{"key":"k-1","text":"- [ ] row 1","held":true}"##,
        ));
        let v = candidates_view(&c, &CandQuery::default(), chrono::Local::now());
        assert_eq!(
            (v["table"]["total"].as_u64(), v["auto"].as_u64()),
            (Some(2), Some(1))
        );
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows[0]["key"], "k-0");
        assert_eq!(rows[0]["rank"], 1);
        assert_eq!(rows[0]["title"], "row 0");
        assert_eq!(rows[0]["start_label"], "auto dispatch");
        assert_eq!(rows[1]["start_label"], "man held");
        assert!(v["table"].get("pager").is_none(), "one page is unpaged");
        let b = candidates_view(
            &hub_queue::parse_candidates(
                r##"{"key":"k-2","prio":0,"blocked":["judge: skip, vague"],"active":true,"project":"ar"}"##,
            ),
            &CandQuery::default(),
            chrono::Local::now(),
        );
        let facet = |v: &serde_json::Value, key: &str| -> Vec<(String, u64)> {
            v["table"]["facets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["key"] == key)
                .unwrap()["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| {
                    (
                        x["value"].as_str().unwrap().into(),
                        x["n"].as_u64().unwrap(),
                    )
                })
                .collect()
        };
        assert_eq!(facet(&b, "blocked"), [("judge: skip".to_string(), 1)]);
        assert_eq!(b["table"]["states"][2]["name"], "blocked");
        assert_eq!(b["table"]["states"][2]["n"], 1);
        assert_eq!(b["urgent_blocked"], 1);
        assert_eq!(b["table"]["links"][0]["project"], "#projects/ar");
        assert_eq!(
            b["uncovered"].as_array().unwrap().len(),
            0,
            "a skip is not a gap in cover"
        );
        use chrono::TimeZone;
        let at = |d, h| {
            chrono::Local
                .with_ymd_and_hms(2026, 11, d, h, 7, 0)
                .unwrap()
        };
        let kept = Candidates {
            written: Some(at(9, 8).into()),
            ..Candidates::default()
        };
        let none = candidates_view(&kept, &CandQuery::default(), at(9, 9));
        assert_eq!(none["rows"].as_array().unwrap().len(), 0);
        assert_eq!(none["as_of"], "08:07", "the page stamps the fold with it");
        assert_eq!(
            candidates_view(&kept, &CandQuery::default(), at(10, 9))["as_of"],
            "Nov 9 08:07",
            "the same kept parse names its day the next morning"
        );
    }

    #[test]
    fn a_candidates_search_finds_rows_past_the_first_page_on_the_server() {
        let per = layout::page_rows("candidates");
        let lines: Vec<String> = (0..per + 20)
            .map(|i| {
                format!(
                    r#"{{"key":"k-{i}","project":"p{}","text":"- [ ] row {i}"}}"#,
                    i % 2
                )
            })
            .collect();
        let c = hub_queue::parse_candidates(&lines.join("\n"));
        let keys = |v: &serde_json::Value| -> Vec<String> {
            v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["key"].as_str().unwrap().to_string())
                .collect()
        };
        let all = candidates_view(&c, &CandQuery::default(), chrono::Local::now());
        assert_eq!(keys(&all).len(), per);
        assert_eq!(all["table"]["pager"]["pages"], 2);
        assert!(
            !keys(&all).contains(&"k-45".to_string()),
            "the control: past the first page"
        );
        let q = CandQuery {
            cq: "key:=k-45".into(),
            ..Default::default()
        };
        let one = candidates_view(&c, &q, chrono::Local::now());
        assert_eq!(keys(&one), ["k-45"]);
        assert_eq!(one["table"]["shown"], 1);
        assert!(one["table"].get("pager").is_none(), "one page is unpaged");
        assert_eq!(one["table"]["links"].as_array().unwrap().len(), 1);
        let p1 = CandQuery {
            cq: "project:p1".into(),
            csort: "rank".into(),
            ..Default::default()
        };
        let v = candidates_view(&c, &p1, chrono::Local::now());
        assert_eq!(keys(&v)[0], "k-49", "biggest rank first");
        assert!(v["table"].get("pager").is_none(), "25 rows fit on one page");
        let two = CandQuery {
            cpg: "2".into(),
            ..Default::default()
        };
        let v = candidates_view(&c, &two, chrono::Local::now());
        assert_eq!(keys(&v).len(), 20);
        assert_eq!(keys(&v)[0], format!("k-{per}"));
        assert_eq!(v["table"]["pager"]["page"], 2);
        assert_eq!(v["table"]["links"].as_array().unwrap().len(), 20);
        assert!(v.get("more").is_none());
    }
}
