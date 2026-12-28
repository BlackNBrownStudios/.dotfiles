//! `/api/home/cards`: Home's status cards (`hub_core::cards`), the work site's only and red first
//! (`cards::site`: Needs you from Home's read, Tasks and Projects), each from its tab's
//! own kept read, so a card and its tab show the same numbers; it runs only those readers (`get`).
//! The widget, the push and the Overview read every card (`read`: Needs you, Main red, then the
//! grid, one card per tab and Done today, ten readers). It is its own read beside `/api/home`
//! because it adds a Home build (`home_read`, the build `/api/home` and the badge each run) and
//! the projects gather, and Home's Needs you table must not wait on them. The Tasks card maps the
//! board Home itself keeps (`board::KEPT`), so the grid adds no `notes board` read.

use axum::extract::State;
use axum::Json;
use hub_core::cards::{self, Card};
use hub_core::home::Home;
use hub_core::money::Source;
use hub_core::projects;
use hub_core::releases::{self, Releases};
use hub_core::session_actions::System;

use hub_core::tasks::Feed;
use std::sync::Arc;

use std::future::Future;
use std::ops::Deref;
use std::time::{Duration, SystemTime};

use crate::cache::{self, off, within, ReadCache, Same, ViewCache};
use crate::Shared;

/// release-state's read takes seconds and Home re-reads on every queue event, so the card keeps
/// one for half a minute; the Releases tab reads its own fresh.
static RELEASES: ReadCache<Releases, 30> = ReadCache::new("releases-card");

/// The Trader card's Prometheus read (`money::trader_today`), kept five minutes: the paper league
/// marks every few minutes and the broker read runs hourly, so a fresher read says nothing new.
static TRADER: ReadCache<Vec<Source>, 300> = ReadCache::new("trader-card");

/// A read as the grid takes it, through any pointer the cache keeps it behind.
fn got<T: ?Sized, P: Deref<Target = T>>(r: &Result<P, String>) -> cards::Got<'_, T> {
    Some(r.as_ref().map(|p| &**p).map_err(String::as_str))
}

/// Home's cards, reading only what they take: Home's read for Needs you, the board Home keeps and
/// the projects gather. Every other site's reader is the Overview's and the widget's (`read`).
pub async fn get(State(s): State<Shared>) -> Json<Vec<Card>> {
    let (home, feed, projects) = tokio::join!(
        crate::home_read(&s),
        crate::board::kept(),
        crate::projects::kept(),
    );
    let board = board(&feed);
    let home = home.as_deref().map_err(String::as_str);
    Json(
        page(home, board, got(&projects))
            .into_iter()
            .map(Card::drawn)
            .collect(),
    )
}

/// The kept board feed as the grid takes it: a failed read, or a feed that failed, is its error.
fn board(r: &Result<Arc<Result<Feed, String>>, String>) -> Result<&Feed, &str> {
    match r {
        Ok(f) => f.as_ref().as_ref().map_err(String::as_str),
        Err(e) => Err(e.as_str()),
    }
}

/// Home's page cards over the reads its work cards take; a card whose read is not here would say
/// reading for ever, which `home_reads_every_card_it_draws` checks.
fn page(
    home: Result<&Home, &str>,
    board: Result<&hub_core::tasks::Feed, &str>,
    projects: cards::Got<'_, projects::Projects>,
) -> Vec<Card> {
    let mut all = home_cards(Some(home));
    all.extend(cards::grid(&cards::Reads {
        board: Some(board),
        projects,
        now: hub_core::jobs::now(),
        ..Default::default()
    }));
    cards::site(&all, "work")
}

/// `/api/overview`: the Overview's sections (`hub_core::cards::overview`), work's, the agents' and ops'
/// headline cards from the same grid Home and the widget take, Main red included (it is an ops
/// card there, not Needs you's rows). Each card's source is waited on at most `COLD_WAIT`, so a
/// cold one (the server just started) holds no other card: it says reading, and its `ready` has
/// the page read again once it lands.
pub async fn overview(State(s): State<Shared>) -> Json<Vec<cards::Section>> {
    let all = every(&s, Some(COLD_WAIT))
        .await
        .into_iter()
        .map(Card::drawn)
        .collect();
    Json(cards::overview(all))
}

/// How long the Overview waits on one card's source. A kept read answers from memory in
/// milliseconds; only a cold one runs past this. The releases read starts once Home's four reads
/// (the queue's items among them) are in, so one of them cold and a cold releases read wait twice this.
const COLD_WAIT: Duration = Duration::from_millis(250); // mechanism: a page answers in about this

/// How often the widget and the push read every card, at most. Their readers are machines (the
/// phone widget about every 15 s, agent-mqtt-publish every 45 s, hub-figure on each fleet host
/// every 60 s), and each full read reruns every tab's stale source, so with no page open they
/// held agent-web at about 1 core and peaked at 4 to 7.5 (ar-8484). One full read costs about
/// 90 CPU-seconds of CLIs (`fleet-bench reds` and `models`, `settings`, agent-queue), so at this
/// floor it averages about 0.3 core. Inside it they answer the last full read; an open page reads
/// its own sources at their floors.
// mechanism: bounds how often a machine reader reruns every source, not an operator setting
const READ_EVERY: i64 = 300;

/// Every card, in `cards::ORDER`: Needs you and Main red, then the grid, and when it was read.
/// The widget takes all of it whole; the Overview takes it drawn (`Card::drawn`), each section
/// its site's own (`cards::site`). Home reads only Work's (`get`).
/// Each read is kept with its time (`last`), for a reader that answers in a bounded time, and a
/// read within `READ_EVERY` of the last one answers that one. One runs at a time (`FLIGHT`), so
/// the warm-up, the push and the widget behind one in flight take its answer instead of each
/// starting another.
pub(crate) async fn read(s: &Shared) -> (Vec<Card>, i64) {
    let _one = FLIGHT.lock().await;
    let started = hub_core::jobs::now();
    let kept = LAST.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(kept) = recent(kept.as_ref(), started) {
        return kept;
    }
    let all = every(s, None).await;
    *LAST.lock().unwrap_or_else(|p| p.into_inner()) = Some((all.clone(), started));
    (all, started)
}

/// Held by the full card read in flight (`read`).
pub(crate) static FLIGHT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How long after `now` a full read that started at `at` lets the next one start (`READ_EVERY`).
pub(crate) fn due(at: i64, now: i64) -> Duration {
    Duration::from_secs((at + READ_EVERY - now).clamp(0, READ_EVERY) as u64)
}

/// The kept full read when it started less than `READ_EVERY` before `now`. A clock set back
/// past it reads again rather than keep it until the clock catches up.
fn recent(last: Option<&(Vec<Card>, i64)>, now: i64) -> Option<(Vec<Card>, i64)> {
    last.filter(|(_, at)| (0..READ_EVERY).contains(&(now - at)))
        .cloned()
}

/// Every card, each source waited on at most `wait` (`source`), the kept draw over them (`drawn`).
async fn every(s: &Shared, wait: Option<Duration>) -> Vec<Card> {
    cards::with_bar((*drawn(&CARDS, sources(s, wait).await).await).clone())
}

/// The newest `read` that landed and when it started: the push, the warm-up and the widget each
/// read every card, and a widget past its wait answers this one.
static LAST: std::sync::Mutex<Option<(Vec<Card>, i64)>> = std::sync::Mutex::new(None);

/// Home's two cards with every other one reading, and when Home was built: what a widget answers
/// from a start until its first full read lands (`home_landed`), so a source Home does not take
/// holds back only its own card.
static FIRST_HOME: std::sync::Mutex<Option<(Vec<Card>, i64)>> = std::sync::Mutex::new(None);

/// Keeps a Home the cards built before any full read landed (`FIRST_HOME`).
fn home_landed(home: &Result<Arc<Home>, String>) {
    if LAST.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
        return;
    }
    let now = hub_core::jobs::now();
    let home = home.as_deref().map_err(String::as_str);
    let first = Some((only_home(Some(home), now), now));
    *FIRST_HOME.lock().unwrap_or_else(|p| p.into_inner()) = first;
}

/// The last full read with its time. Before one has landed (the server just started), the cards
/// over Home alone once it is built, else every card saying it is reading, as of now.
pub(crate) fn last() -> (Vec<Card>, i64) {
    let kept =
        |k: &std::sync::Mutex<Option<_>>| k.lock().unwrap_or_else(|p| p.into_inner()).clone();
    kept(&LAST)
        .or_else(|| kept(&FIRST_HOME))
        .unwrap_or_else(|| {
            let now = hub_core::jobs::now();
            (reading(now), now)
        })
}

/// Every card `read` draws, each saying it is reading.
fn reading(now: i64) -> Vec<Card> {
    only_home(None, now)
}

/// Every card `read` draws over Home's read alone, the others saying they are reading.
fn only_home(home: Option<Result<&Home, &str>>, now: i64) -> Vec<Card> {
    let mut all = home_cards(home);
    all.extend(cards::grid(&cards::Reads {
        now,
        ..Default::default()
    }));
    cards::with_bar(all)
}

/// The two cards Home's read draws, as (tab, title).
const NEEDS: (&str, &str) = ("needs", "Needs you");
const RED: (&str, &str) = ("red", "Main red");

/// Needs you and Main red, from Home's read: reading before it lands, NO DATA on both when it
/// could not be read.
fn home_cards(home: Option<Result<&Home, &str>>) -> Vec<Card> {
    match home {
        None => vec![Card::reading(NEEDS.0, NEEDS.1), Card::reading(RED.0, RED.1)],
        Some(Ok(h)) => vec![cards::needs(h), cards::main_red(h)],
        Some(Err(e)) => vec![
            Card::failed(NEEDS.0, NEEDS.1, "", e),
            Card::failed(RED.0, RED.1, "", e),
        ],
    }
}

/// One card's source: awaited whole with no `wait` (the widget, the push and the warm-up read
/// every card), else None past `wait`, and the read goes on to fill its cache and announce `name`
/// once it lands. A read that panicked is its error.
async fn source<T: Send + 'static>(
    wait: Option<Duration>,
    name: &'static str,
    read: impl Future<Output = T> + Send + 'static,
) -> Option<Result<T, String>> {
    match wait {
        None => Some(Ok(read.await)),
        Some(w) => within(w, read, move |_| cache::ready(name)).await,
    }
}

/// A source whose read is itself a Result, as one.
fn flat<T>(r: Option<Result<Result<T, String>, String>>) -> Option<Result<T, String>> {
    r.map(|r| r.and_then(|v| v))
}

/// A source that did not answer within the wait, answered by the last read that landed, if any.
/// A source that answered, an error included, is its own.
fn or_last<T>(src: Src<Result<T, String>>, last: Option<T>) -> Src<Result<T, String>> {
    src.or_else(|| last.map(|v| Ok(Ok(v))))
}

/// A source as the grid takes it: None before it lands.
fn held<T>(r: &Option<Result<T, String>>) -> cards::Got<'_, T> {
    r.as_ref().map(|r| r.as_ref().map_err(String::as_str))
}

/// A kept source, behind its pointer, as the grid takes it.
fn kept<T: ?Sized, P: Deref<Target = T>>(r: &Option<Result<P, String>>) -> cards::Got<'_, T> {
    r.as_ref().and_then(got)
}

/// How old a kept view's ages and clock text get: its key, not this, ends a kept view.
const VIEW_SECS: u64 = 30; // mechanism: how stale a drawn age may be

/// The Home build over its reads, kept while each is the same one (`ViewCache`): `/api/home`, the
/// badge, an ask-held item's cards and the cards' Needs you each take this one build.
static HOME: ViewCache<Home, VIEW_SECS, HomeKey> = ViewCache::new("home-view");
type HomeKey = (
    Same<crate::HomeParts>,
    Same<Result<Feed, String>>,
    crate::queue::ReadsKey,
    Same<InfraRead>,
);
/// The Infra tab's kept answer.
type InfraRead = (
    hub_core::infra::Infra,
    serde_json::Map<String, serde_json::Value>,
);

/// What Home is built from, each the kept read behind it.
#[derive(Clone)]
pub(crate) struct HomeReads {
    pub(crate) parts: Arc<crate::HomeParts>,
    pub(crate) feed: Arc<Result<Feed, String>>,
    pub(crate) queue: crate::queue::Reads,
    pub(crate) infra: Arc<InfraRead>,
}

/// Home over its four reads, as `/api/home` (`home_built`) and the cards (`home_of`) both build
/// it. A failed read or build is logged on stderr naming which one, so a Needs you card that errors
/// leaves its cause in the journal.
pub(crate) async fn home_from(
    log: &Logged,
    parts: Result<Arc<crate::HomeParts>, String>,
    feed: Result<Arc<Result<Feed, String>>, String>,
    queue: Result<crate::queue::Reads, String>,
    infra: Result<Arc<InfraRead>, String>,
) -> Result<(Arc<Home>, HomeReads), String> {
    let built = match reads_of(parts, feed, queue, infra) {
        Ok((parts, feed, queue, infra)) => {
            let reads = HomeReads {
                parts,
                feed,
                queue,
                infra,
            };
            match home(reads.clone()).await {
                Ok(h) => Ok((h, reads)),
                Err(e) => Err(("the build", e)),
            }
        }
        Err(failed) => Err(failed),
    };
    if let Some(line) = log.next(built.as_ref().err()) {
        eprintln!("{line}");
    }
    built.map_err(|(_, e)| e)
}

/// Home's reads in the order it takes them, or the first that failed, named.
fn reads_of<P, F, Q, I>(
    parts: Result<P, String>,
    feed: Result<F, String>,
    queue: Result<Q, String>,
    infra: Result<I, String>,
) -> Result<(P, F, Q, I), (&'static str, String)> {
    Ok((
        parts.map_err(|e| ("the home parts read", e))?,
        feed.map_err(|e| ("the board feed read", e))?,
        queue.map_err(|e| ("the queue read", e))?,
        infra.map_err(|e| ("the infra read", e))?,
    ))
}

/// The last Home failure one builder logged: one that repeats on every request logs once, and a
/// build that lands clears it, so the same failure coming back later logs again. One per builder,
/// so the two never clear or overwrite each other's line.
pub(crate) struct Logged {
    site: &'static str,
    last: std::sync::Mutex<Option<String>>,
}
/// `/api/home`'s builder (`home_built`).
pub(crate) static API_HOME: Logged = Logged::new("/api/home");
/// The cards' builder (`home_of`), which `/widget.json`'s needs figures read.
static CARDS_HOME: Logged = Logged::new("cards");

impl Logged {
    const fn new(site: &'static str) -> Self {
        Logged {
            site,
            last: std::sync::Mutex::new(None),
        }
    }

    /// The line to log for this outcome: None for a build that landed or a repeat of the last.
    fn next(&self, failed: Option<&(&str, String)>) -> Option<String> {
        let site = self.site;
        let line = failed
            .map(|(which, e)| format!("agent-web: Home not built for {site}: {which} failed: {e}"));
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if *last == line {
            return None;
        }
        last.clone_from(&line);
        line
    }
}

/// Home over its reads, built once per set of them; a build that panicked is its error.
async fn home(r: HomeReads) -> Result<Arc<Home>, String> {
    let key = (
        Same::of(&r.parts),
        Same::of(&r.feed),
        r.queue.key(),
        Same::of(&r.infra),
    );
    HOME.get(key, move || {
        build_home(&r.parts, &r.queue.queue(), &r.feed, &r.infra.0)
    })
    .await
}

/// Home over its own parts and the queue, board and infra reads.
fn build_home(
    p: &crate::HomeParts,
    queue: &hub_core::queue::Queue,
    feed: &Result<Feed, String>,
    infra: &hub_core::infra::Infra,
) -> Home {
    let now = hub_core::jobs::now();
    let mut home = hub_core::home::build(Some(&p.state), Some(queue), Some(feed), Some(infra), now);
    home.set_proposals(&p.open);
    home
}

/// Every card, kept while each source under it is the same read (`Sources::key`): the Overview,
/// the widget and the push each take this one draw.
static CARDS: Cards = ViewCache::new("cards-view");
type Cards = ViewCache<Vec<Card>, VIEW_SECS, Key>;

/// A card source as the grid holds it: None while it is cold past the wait.
type Src<T> = Option<Result<T, String>>;
/// A source by identity, the part of the cards' key it adds: a cold one None, a failed one its words.
type Id<T> = Option<Result<Same<T>, String>>;

fn id<T>(s: &Src<Arc<T>>) -> Id<T> {
    s.as_ref().map(Same::of_read)
}

/// Every card's sources, each bounded by the wait, and the Home build over them; by default each
/// one still cold.
#[derive(Default)]
struct Sources {
    infra: Src<Arc<InfraRead>>,
    queue: Src<crate::queue::Reads>,
    verdict: Src<Arc<hub_core::queue_verdict::Verdict>>,
    sessions: Src<Arc<crate::sessions::Read>>,
    alerts: Src<Arc<hub_core::alerts::Alerts>>,
    costs: Src<Arc<hub_core::costs::Costs>>,
    schedules: Src<Arc<hub_core::schedules::Schedules>>,
    projects: Src<Arc<projects::Projects>>,
    feed: Src<Arc<Result<Feed, String>>>,
    home: Src<Arc<Home>>,
    releases: Src<Arc<Releases>>,
    /// Each Flow stage's count, what the Flow tab's rail draws (`tasks::counts`).
    counts: Src<std::collections::BTreeMap<String, u64>>,
    trader: Src<Arc<Vec<Source>>>,
    /// The flow snapshot's write time, which `pipeline::read` reads in the draw.
    pipeline: Option<SystemTime>,
    /// The projects of today's merged PRs (`phone::merged_today`, a stat when unchanged).
    merged: Option<Vec<String>>,
}

/// Every source by identity: a refresh, a cold source landing or a new error is a new key.
#[derive(PartialEq)]
struct Key {
    infra: Id<InfraRead>,
    queue: Option<Result<crate::queue::ReadsKey, String>>,
    verdict: Id<hub_core::queue_verdict::Verdict>,
    sessions: Id<crate::sessions::Read>,
    alerts: Id<hub_core::alerts::Alerts>,
    costs: Id<hub_core::costs::Costs>,
    schedules: Id<hub_core::schedules::Schedules>,
    projects: Id<projects::Projects>,
    feed: Id<Result<Feed, String>>,
    home: Id<Home>,
    releases: Id<Releases>,
    counts: Src<std::collections::BTreeMap<String, u64>>,
    trader: Id<Vec<Source>>,
    pipeline: Option<SystemTime>,
    merged: Option<Vec<String>>,
}

impl Sources {
    fn key(&self) -> Key {
        Key {
            infra: id(&self.infra),
            queue: self
                .queue
                .as_ref()
                .map(|r| r.as_ref().map(|q| q.key()).map_err(Clone::clone)),
            verdict: id(&self.verdict),
            sessions: id(&self.sessions),
            alerts: id(&self.alerts),
            costs: id(&self.costs),
            schedules: id(&self.schedules),
            projects: id(&self.projects),
            feed: id(&self.feed),
            home: id(&self.home),
            releases: id(&self.releases),
            counts: self.counts.clone(),
            trader: id(&self.trader),
            pipeline: self.pipeline,
            merged: self.merged.clone(),
        }
    }

    /// The Flow card's rail, as the Flow tab builds it (`tasks::rail`): reading until the queue
    /// and the stage counts are in; the inbox and Board counts are the kept board feed's.
    fn rail(
        &self,
        queue: Option<&Result<hub_core::queue::Queue, String>>,
        pipeline: &Result<Option<hub_core::pipeline::Pipeline>, String>,
        now: i64,
    ) -> Option<hub_core::flow::Rail> {
        let (q, counts) = (queue?, self.counts.as_ref()?);
        let feed = (self.feed.as_ref())
            .and_then(|r| r.as_ref().ok())
            .and_then(|f| f.as_ref().as_ref().ok());
        Some(hub_core::flow::Rail::build_counted(
            q.as_ref().ok(),
            Some(pipeline),
            hub_core::flow::Board::of(feed),
            &hub_core::stage_switch::Stages::read(),
            now,
            counts.as_ref().ok(),
        ))
    }

    /// Every card, in `cards::ORDER`: Needs you and Main red, then the grid. The Sessions card's
    /// Need you is the sessions Home's Needs you stands for (`Home::waiting_sessions`), so the two
    /// cards come from one build and read one number (ar-8059).
    fn draw(&self) -> Vec<Card> {
        let mut queue = self
            .queue
            .as_ref()
            .map(|r| r.as_ref().map(|q| q.queue()).map_err(Clone::clone));
        // The Queue card's Flow rows and room parts.
        if let (Some(Ok(q)), Some(Ok(v))) = (queue.as_mut(), &self.verdict) {
            q.verdict = Some((**v).clone());
        }
        let home = self
            .home
            .as_ref()
            .map(|h| h.as_deref().map_err(String::as_str));
        let waits = home.map(|h| h.map(|h| h.waiting_sessions()));
        // A worker that died is a failed read, said on the Queue card, never no bottleneck.
        let pipeline = hub_core::pipeline::read();
        let sessions = self.sessions.as_ref();
        let infra = self
            .infra
            .as_ref()
            .map(|r| r.as_ref().map(|a| &a.0).map_err(String::as_str));
        let now = hub_core::jobs::now();
        let rail = self.rail(queue.as_ref(), &pipeline, now);
        let needs = home.and_then(Result::ok).map(|h| h.waiting().count);
        let fleet = hub_core::fleet_switch::FleetSwitch::now();
        let mut all = home_cards(home);
        all.extend(cards::grid(&cards::Reads {
            sessions: sessions.map(|r| {
                r.as_ref()
                    .map(|r| r.rows.as_slice())
                    .map_err(String::as_str)
            }),
            waits: waits.as_ref().map(|w| w.as_ref().map_err(|e| *e)),
            silent: sessions
                .and_then(|r| r.as_ref().ok())
                .map_or(&[], |r| r.silent.as_slice()),
            board: self.feed.as_ref().map(board),
            queue: held(&queue),
            merged: self.merged.as_deref(),
            now,
            pipeline: Some(&pipeline),
            alerts: kept(&self.alerts),
            infra,
            fleet: Some(&fleet),
            costs: kept(&self.costs),
            releases: kept(&self.releases),
            schedules: kept(&self.schedules),
            projects: kept(&self.projects),
            rail: rail.as_ref(),
            needs,
            trader: kept(&self.trader),
        }));
        all
    }
}

/// What Home is built from, as the cards' sources hold it: infra, queue, board feed, home parts.
type HomeSrcs = (
    Src<Arc<InfraRead>>,
    Src<crate::queue::Reads>,
    Src<Arc<Result<Feed, String>>>,
    Src<Arc<crate::HomeParts>>,
);

/// Every source, each bounded by `wait`, joined by `gathered`.
async fn sources(s: &Shared, wait: Option<Duration>) -> Sources {
    let at = |s: &Shared| s.clone();
    let (s1, s2, s3, s4, s5, s6) = (at(s), at(s), at(s), at(s), at(s), at(s));
    // Both on the heap: held inline, these two branches overflowed a request's stack in a debug build.
    let four = Box::pin(async {
        let (infra, queue, feed, parts) = tokio::join!(
            source(wait, "infra", async move { s1.infra.answer().await }),
            source(wait, "queue", async move { s2.queue.reads().await }),
            source(wait, "board", crate::board::kept()),
            source(wait, "home", async move {
                s6.home.get((), crate::HomeParts::read).await
            }),
        );
        (infra, queue, flat(feed), flat(parts))
    });
    let rest = Box::pin(async {
        let (verdict, sessions, alerts, costs, schedules, projects, flow) = tokio::join!(
            source(wait, "queue-verdict", crate::queue::kept_verdict()),
            source(wait, "session-table", async move {
                s3.session_table.read(&s3).await
            }),
            source(
                wait,
                "alerts",
                async move { s4.alerts.read(&s4.infra).await }
            ),
            source(wait, "costs", crate::costs::read()),
            source(wait, "schedules", async move {
                s5.schedules.read(&s5.alerts).await
            }),
            source(wait, "projects", crate::projects::kept()),
            flow_and_trader(at(s), wait),
        );
        Sources {
            verdict,
            sessions: flat(sessions),
            // The alerts join goes cold at every refresh of what it joins: the last one answers meanwhile.
            alerts: flat(or_last(alerts, s.alerts.latest())),
            costs: flat(costs),
            schedules: flat(schedules),
            projects: flat(projects),
            counts: flow.0,
            trader: flow.1,
            ..Sources::default()
        }
    });
    gathered(four, rest, |items| releases_of(items, wait), home_landed).await
}

/// Home's four reads and what waits on them (the Home build, handed to `landed` as it lands, and
/// `releases` on the queue's items) beside the `rest`. Home judges its parts against the clock when
/// it is built, so it never waits on the rest: one cold source there read a running fleet state as
/// stopped (ar-11320).
async fn gathered<R: Future<Output = Src<Arc<Releases>>>>(
    four: impl Future<Output = HomeSrcs>,
    rest: impl Future<Output = Sources>,
    releases: impl FnOnce(Option<crate::queue::Reads>) -> R,
    landed: impl FnOnce(&Result<Arc<Home>, String>),
) -> Sources {
    let over_four = async {
        let (infra, queue, feed, parts) = four.await;
        let items = queue.as_ref().and_then(|q| q.as_ref().ok()).cloned();
        let home = async {
            let home = home_of(&parts, &feed, &queue, &infra).await;
            if let Some(h) = &home {
                landed(h);
            }
            home
        };
        let (releases, home) = tokio::join!(releases(items), home);
        (infra, queue, feed, home, releases)
    };
    let ((infra, queue, feed, home, releases), rest) = tokio::join!(over_four, rest);
    // The day-log read keeps its last parse until the record changes (`phone::merged_today`).
    let stamps = off(|| {
        let merged = hub_core::phone::merged_today();
        (hub_core::pipeline::written(), merged)
    });
    let (pipeline, merged) = stamps.await.unwrap_or_default();
    Sources {
        infra,
        queue,
        feed,
        home,
        releases,
        pipeline,
        merged,
        ..rest
    }
}

/// The Releases card's read: release-state waits on the queue's items.
async fn releases_of(
    items: Option<crate::queue::Reads>,
    wait: Option<Duration>,
) -> Src<Arc<Releases>> {
    let items = items?;
    let read = move || releases::read(&System, &items.items().unwrap_or_default());
    flat(source(wait, "releases-card", RELEASES.get((), off(read))).await)
}

/// The Flow card's stage counts (`tasks::counts`) and the Trader card's accounts (`TRADER`).
async fn flow_and_trader(
    s: Shared,
    wait: Option<Duration>,
) -> (
    Src<std::collections::BTreeMap<String, u64>>,
    Src<Arc<Vec<Source>>>,
) {
    let now = hub_core::jobs::now();
    let trader = TRADER.get(
        (),
        off(move || hub_core::money::trader_today_from_prom(now)),
    );
    let (counts, trader) = tokio::join!(
        source(wait, "flow-counts", async move {
            crate::tasks::counts(&s).await
        }),
        source(wait, "trader-card", trader),
    );
    (counts, flat(trader))
}

/// Home over the same reads: None (reading) while one is cold, failed with the first that failed.
async fn home_of(
    parts: &Src<Arc<crate::HomeParts>>,
    feed: &Src<Arc<Result<Feed, String>>>,
    queue: &Src<crate::queue::Reads>,
    infra: &Src<Arc<InfraRead>>,
) -> Src<Arc<Home>> {
    let (Some(p), Some(f), Some(q), Some(i)) = (parts, feed, queue, infra) else {
        return None;
    };
    let built = home_from(&CARDS_HOME, p.clone(), f.clone(), q.clone(), i.clone()).await;
    Some(built.map(|(home, _)| home))
}

/// Every card drawn over `src`, the kept draw while each of its reads is the same one; a draw
/// that panicked is every card failed with why.
async fn drawn(cache: &Cards, src: Sources) -> Arc<Vec<Card>> {
    let key = src.key();
    cache
        .get(key, move || src.draw())
        .await
        .unwrap_or_else(|e| {
            let all = reading(hub_core::jobs::now()).into_iter();
            Arc::new(
                all.map(|c| Card::failed(c.tab, c.title, "", e.clone()))
                    .collect(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_home_build_logs_the_read_that_failed_once() {
        let log = Logged::new("test");
        let last = || log.last.lock().unwrap().clone();
        let parts = Ok(Arc::new(crate::HomeParts {
            state: serde_json::Value::Null,
            open: Ok(Vec::new()),
        }));
        let feed = Err("notes board exited 1".to_string());
        let built = home_from(&log, parts, feed, Err("q".into()), Err("i".into())).await;
        // The card keeps the read's own words; the journal line names the read.
        assert_eq!(built.err().as_deref(), Some("notes board exited 1"));
        let line =
            "agent-web: Home not built for test: the board feed read failed: notes board exited 1";
        assert_eq!(last().as_deref(), Some(line));
        // The same failure on the next request is already in the journal.
        let failed = ("the board feed read", "notes board exited 1".to_string());
        assert_eq!(log.next(Some(&failed)), None);
        // Another cause logs; a build that lands logs nothing and lets the old cause log again.
        let build = ("the build", "panicked".to_string());
        let said = log.next(Some(&build)).unwrap();
        assert!(said.ends_with("the build failed: panicked"), "{said}");
        assert_eq!(log.next(None), None);
        assert!(log.next(Some(&build)).is_some());
        // Each read is named by its own place: the first that failed wins.
        let ok = || Ok::<(), String>(());
        let e = || Err::<(), String>("x".into());
        let which = |r: Result<((), (), (), ()), (&'static str, String)>| r.unwrap_err().0;
        assert_eq!(which(reads_of(e(), e(), ok(), ok())), "the home parts read");
        assert_eq!(which(reads_of(ok(), ok(), e(), ok())), "the queue read");
        assert_eq!(which(reads_of(ok(), ok(), ok(), e())), "the infra read");
        assert!(reads_of(ok(), ok(), ok(), ok()).is_ok());
    }

    /// With no page open the cards are the only reader of Home's parts, one `READ_EVERY` or more
    /// apart. Answered the parts kept from the read before, `home::build` judged a fleet state a
    /// cycle old against now, the Needs you card failed, and its figures dropped (ar-11316).
    #[tokio::test(start_paused = true)]
    async fn a_cards_read_after_an_idle_cycle_does_not_judge_its_state_as_stopped() {
        let (_events, rx) = tokio::sync::broadcast::channel(4);
        let home = crate::home_cache(rx);
        let (epoch, start) = (hub_core::jobs::now(), tokio::time::Instant::now());
        let now = || epoch + start.elapsed().as_secs() as i64;
        // fleet-state.timer keeps writing: each read finds a state half a minute old.
        let read = |at: i64| {
            move || crate::HomeParts {
                state: serde_json::json!({ "generated_epoch": at - 30 }),
                open: Ok(Vec::new()),
            }
        };
        home.get((), read(now())).await.unwrap();
        tokio::time::advance(Duration::from_secs(READ_EVERY as u64)).await;
        let parts = home.get((), read(now())).await.unwrap();
        let built = hub_core::home::build(Some(&parts.state), None, None, None, now());
        let errors: Vec<_> = built.errors.iter().map(|e| e.full()).collect();
        assert!(
            !errors.iter().any(|e| e.contains("stopped reporting")),
            "{errors:?}"
        );
    }

    #[test]
    fn a_machine_read_inside_the_floor_answers_the_last_full_read() {
        let kept = (reading(1_000), 1_000);
        let at = |now| recent(Some(&kept), now).map(|(_, at)| at);
        assert_eq!(at(1_000), Some(1_000));
        assert_eq!(
            at(1_000 + READ_EVERY - 1),
            Some(1_000),
            "inside the floor: kept"
        );
        // Negative controls: past the floor, with nothing kept, or with the clock set back, it reads.
        assert_eq!(at(1_000 + READ_EVERY), None);
        assert!(recent(None, 1_000).is_none());
        assert_eq!(at(999), None);
        // A reader put off by the floor reads again when it ends, never before and never later.
        assert_eq!(
            due(1_000, 1_010),
            Duration::from_secs((READ_EVERY - 10) as u64)
        );
        assert_eq!(due(1_000, 1_000 + READ_EVERY + 5), Duration::ZERO);
        assert_eq!(due(1_000, 900), Duration::from_secs(READ_EVERY as u64));
    }

    #[test]
    fn home_draws_work_cards_and_the_widget_every_card() {
        let mut all = home_cards(Some(Ok(&hub_core::home::Home::default())));
        all.extend(cards::grid(&Default::default()));
        let all = cards::with_bar(all);
        let tabs: Vec<_> = all.iter().map(|c| c.tab).collect();
        assert_eq!(tabs, cards::ORDER, "the widget reads every card");
        let drawn: Vec<_> = cards::site(&all, "work").iter().map(|c| c.tab).collect();
        // Over empty reads Tasks and Projects outrank Needs you (red first, then amber and no
        // data, then green); Main red is an ops card, so Home leaves it out.
        assert_eq!(
            drawn,
            ["board", "projects", "needs"],
            "work's Home draws work's cards, red first"
        );
    }

    #[test]
    fn home_reads_every_card_it_draws() {
        let (feed, projects) = Default::default();
        let drawn = page(Ok(&Default::default()), Ok(&feed), Some(Ok(&projects)));
        let tabs: Vec<_> = drawn.iter().map(|c| c.tab).collect();
        assert_eq!(tabs, ["board", "projects", "needs"]);
        for c in &drawn {
            assert_ne!(c.unit, "reading", "{}: Home's read leaves it out", c.tab);
        }
    }

    #[test]
    fn before_a_read_lands_the_widget_answers_every_card_reading_in_its_order() {
        let all = reading(0);
        let tabs: Vec<_> = all.iter().map(|c| c.tab).collect();
        assert_eq!(tabs, cards::ORDER);
        assert!(all
            .iter()
            .filter(|c| c.tab != "bar")
            .all(|c| c.unit == "reading"));
        let bar = all.iter().find(|c| c.tab == "bar").unwrap();
        assert!(bar
            .parts
            .iter()
            .all(|p| p.level != hub_core::home::Level::Ok));
    }

    #[tokio::test]
    async fn a_second_overview_over_the_same_reads_does_not_redraw() {
        let cache: Cards = ViewCache::new("test");
        let costs = Arc::new(hub_core::costs::Costs::default());
        let schedules = Arc::new(hub_core::schedules::Schedules::default());
        let over = |c: &Arc<_>| Sources {
            costs: Some(Ok(Arc::clone(c))),
            schedules: Some(Ok(Arc::clone(&schedules))),
            ..Sources::default()
        };
        let first = drawn(&cache, over(&costs)).await;
        let again = drawn(&cache, over(&costs)).await;
        assert!(
            Arc::ptr_eq(&first, &again),
            "the same reads keep the drawn cards"
        );
        // Negative controls: a refreshed read, equal in value, and a cold source landing each draw again.
        let refreshed = drawn(&cache, over(&Arc::new((*costs).clone()))).await;
        assert!(
            !Arc::ptr_eq(&again, &refreshed),
            "a refreshed read draws again"
        );
        let mut landed = over(&costs);
        landed.alerts = Some(Ok(Arc::new(hub_core::alerts::Alerts::default())));
        let landed = drawn(&cache, landed).await;
        assert!(
            !Arc::ptr_eq(&refreshed, &landed),
            "a landed source draws again"
        );
        let red =
            |all: &Arc<Vec<Card>>| all.iter().find(|c| c.tab == "alerts").unwrap().unit.clone();
        assert_eq!(red(&first), "reading");
        assert_ne!(red(&landed), "reading", "the landed source's card is drawn");
    }

    #[tokio::test(start_paused = true)]
    async fn the_overview_answers_while_one_source_is_cold() {
        let wait = Some(Duration::from_secs(1));
        let at = tokio::time::Instant::now();
        let never = std::future::pending::<Result<Arc<hub_core::costs::Costs>, String>>();
        let schedules = async { Ok(Arc::new(hub_core::schedules::Schedules::default())) };
        let (costs, schedules) = tokio::join!(
            source(wait, "costs", never),
            source(wait, "schedules", schedules)
        );
        assert_eq!(
            at.elapsed(),
            Duration::from_secs(1),
            "answered at the bound"
        );
        let (costs, schedules) = (flat(costs), flat(schedules));
        assert!(costs.is_none() && schedules.is_some());
        let all = cards::grid(&cards::Reads {
            costs: kept(&costs),
            schedules: kept(&schedules),
            ..Default::default()
        });
        let unit = |tab: &str| all.iter().find(|c| c.tab == tab).unwrap().unit.clone();
        assert_eq!(unit("costs"), "reading", "the cold card says so");
        assert_ne!(unit("schedules"), "reading", "the kept one draws");
        // Negative control: the widget's read (no wait) waits for a slow source whole.
        let slow = async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            7
        };
        assert_eq!(source(None, "costs", slow).await, Some(Ok(7)));
        assert!(home_cards(None).iter().all(|c| c.unit == "reading"));
    }

    /// A costs read that never lands holds back the full read, never Home: it is built, and the
    /// widget answers its Needs you, while that read is still pending (ar-11320).
    #[tokio::test(start_paused = true)]
    async fn home_is_built_while_a_source_it_does_not_take_is_cold() {
        let now = hub_core::jobs::now();
        let four = async move {
            let parts = crate::HomeParts {
                state: serde_json::json!({ "generated_epoch": now }),
                open: Ok(Vec::new()),
            };
            let stats = Ok(Arc::new(Err("no stats".to_string())));
            let queue = crate::queue::Reads::of(Ok(Arc::new(Ok(Vec::new()))), stats);
            let infra = Arc::new(Default::default());
            let feed = Arc::new(Ok(Feed::default()));
            (
                Some(Ok(infra)),
                Some(Ok(queue)),
                Some(Ok(feed)),
                Some(Ok(Arc::new(parts))),
            )
        };
        let rest = async {
            let never = std::future::pending::<Result<Arc<hub_core::costs::Costs>, String>>();
            Sources {
                costs: flat(source(None, "costs", never).await),
                ..Sources::default()
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        let landed = |h: &Result<Arc<Home>, String>| {
            home_landed(h);
            let _ = tx.send(h.is_ok());
        };
        let full = gathered(four, rest, |_| async { None }, landed);
        // Paused, so a Home that waits on the costs read fails here at once instead of hanging.
        let built = tokio::time::timeout(Duration::from_secs(1), async {
            tokio::select! {
                _ = full => panic!("the full read landed without its costs"),
                ok = rx => ok,
            }
        });
        assert_eq!(built.await, Ok(Ok(true)), "Home is built");
        let (all, at) = last();
        let unit = |tab: &str| all.iter().find(|c| c.tab == tab).unwrap().unit.clone();
        assert_eq!(unit("needs"), "waiting on you");
        assert_ne!(unit("red"), "reading");
        assert_eq!(unit("costs"), "reading", "the cold card still says so");
        assert!(at >= now, "as of the build");
    }

    #[test]
    fn a_cold_alerts_join_draws_the_last_read_and_only_a_cold_one() {
        type A = Arc<hub_core::alerts::Alerts>;
        let last = || Some(A::default());
        let unit = |src: Src<Result<A, String>>| {
            let src = flat(src);
            let all = cards::grid(&cards::Reads {
                alerts: kept(&src),
                ..Default::default()
            });
            all.into_iter().find(|c| c.tab == "alerts").unwrap().unit
        };
        assert_eq!(unit(or_last(None, None)), "reading", "no read yet says so");
        assert_ne!(
            unit(or_last(None, last())),
            "reading",
            "the last read draws"
        );
        // Negative control: a read that answered is drawn as it is, the last one never covers a failure.
        let failed = || Some(Ok(Err("fleet-bench reds: timed out".to_string())));
        let got = or_last(failed(), last());
        assert!(
            matches!(got, Some(Ok(Err(_)))),
            "a failed read stays failed"
        );
    }

    #[test]
    fn a_home_that_could_not_be_read_is_no_data_on_both_cards() {
        let c = home_cards(Some(Err("fleet-sessions: timed out")));
        assert!(c
            .iter()
            .all(|c| c.level == hub_core::home::Level::Nodata && c.error.is_some()));
    }
}
