//! `/api/home/cards`: Home's status cards (`hub_core::cards`), the work site's only and red first
//! (`cards::site`: Needs you from Home's read, Board and Projects), each from its tab's
//! own kept read, so a card and its tab show the same numbers; it runs only those readers (`get`).
//! The widget, the push and the Overview read every card (`read`: Needs you, Main red, then the
//! grid, one card per tab and Done today, ten readers). It is its own read beside `/api/home`
//! because it adds a Home build (`home_read`, the build `/api/home` and the badge each run) and
//! the projects gather, and Home's Needs you table must not wait on them. The Board card maps the
//! board Home itself keeps (`board::KEPT`), so the grid adds no `notes board` read.

use axum::extract::State;
use axum::Json;
use hub_core::cards::{self, Card};
use hub_core::projects;
use hub_core::releases::{self, Releases};
use hub_core::session_actions::System;

use hub_core::tasks::Feed;
use std::sync::Arc;

use std::future::Future;
use std::ops::Deref;
use std::time::Duration;

use crate::cache::{self, off, within, ReadCache};
use crate::Shared;

/// release-state's read takes seconds and Home re-reads on every queue event, so the card keeps
/// one for half a minute; the Releases tab reads its own fresh.
static RELEASES: ReadCache<Releases, 30> = ReadCache::new("releases-card");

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
    home: Result<hub_core::home::Home, String>,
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
/// milliseconds; only a cold one runs past this. The releases read starts once the queue's items
/// are in, so a cold queue and a cold releases read wait twice this.
const COLD_WAIT: Duration = Duration::from_millis(250); // mechanism: a page answers in about this

/// Every card, in `cards::ORDER`: Needs you and Main red, then the grid. The widget takes all of
/// it whole; the Overview and the site roots take it drawn (`Card::drawn`), each site's own
/// (`cards::site`). Home reads only Work's (`get`).
/// Each read is kept with its time (`last`), for a reader that answers in a bounded time.
pub(crate) async fn read(s: &Shared) -> Vec<Card> {
    let started = hub_core::jobs::now();
    let all = every(s, None).await;
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    // Reads overlap (push, warm-up, widget, Overview): one that started earlier and landed later
    // does not replace a newer one.
    if last.as_ref().is_none_or(|(_, at)| *at <= started) {
        *last = Some((all.clone(), started));
    }
    all
}

/// Every card, each source waited on at most `wait` (`source`).
async fn every(s: &Shared, wait: Option<Duration>) -> Vec<Card> {
    let (grid, home) = grid(s, wait).await;
    let mut all = home_cards(home);
    all.extend(grid);
    all
}

/// The newest `read` that landed and when it started: the push, the warm-up and the widget each
/// read every card, and a widget past its wait answers this one.
static LAST: std::sync::Mutex<Option<(Vec<Card>, i64)>> = std::sync::Mutex::new(None);

/// The last full read with its time, or, before one has landed (the server just started), every
/// card saying it is reading, as of now.
pub(crate) fn last() -> (Vec<Card>, i64) {
    let kept = LAST.lock().unwrap_or_else(|p| p.into_inner()).clone();
    kept.unwrap_or_else(|| {
        let now = hub_core::jobs::now();
        (reading(now), now)
    })
}

/// Every card `read` draws, each saying it is reading.
fn reading(now: i64) -> Vec<Card> {
    let mut all = home_cards(None);
    all.extend(cards::grid(&cards::Reads {
        now,
        ..Default::default()
    }));
    all
}

/// The two cards Home's read draws, as (tab, title).
const NEEDS: (&str, &str) = ("needs", "Needs you");
const RED: (&str, &str) = ("red", "Main red");

/// Needs you and Main red, from Home's read: reading before it lands, NO DATA on both when it
/// could not be read.
fn home_cards(home: Option<Result<hub_core::home::Home, String>>) -> Vec<Card> {
    match home {
        None => vec![Card::reading(NEEDS.0, NEEDS.1), Card::reading(RED.0, RED.1)],
        Some(Ok(h)) => vec![cards::needs(&h), cards::main_red(&h)],
        Some(Err(e)) => vec![
            Card::failed(NEEDS.0, NEEDS.1, "", e.clone()),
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

/// A source as the grid takes it: None before it lands.
fn held<T>(r: &Option<Result<T, String>>) -> cards::Got<'_, T> {
    r.as_ref().map(|r| r.as_ref().map_err(String::as_str))
}

/// A kept source, behind its pointer, as the grid takes it.
fn kept<T: ?Sized, P: Deref<Target = T>>(r: &Option<Result<P, String>>) -> cards::Got<'_, T> {
    r.as_ref().and_then(got)
}

/// Home over its own parts and the queue, board and infra reads: the build `/api/home` and the
/// cards each run.
pub(crate) fn build_home(
    p: &crate::HomeParts,
    queue: &hub_core::queue::Queue,
    feed: &Result<Feed, String>,
    infra: &hub_core::infra::Infra,
) -> hub_core::home::Home {
    let now = hub_core::jobs::now();
    let mut home = hub_core::home::build(Some(&p.state), Some(queue), Some(feed), Some(infra), now);
    home.set_proposals(&p.open);
    home
}

/// A card source as the grid holds it: None while it is cold past the wait.
type Src<T> = Option<Result<T, String>>;

/// The grid's first reads, side by side, each bounded by the wait.
struct Sources {
    infra: Src<hub_core::infra::Infra>,
    queue: Src<hub_core::queue::Queue>,
    sessions: Src<Arc<crate::sessions::Read>>,
    alerts: Src<hub_core::alerts::Alerts>,
    costs: Src<Arc<hub_core::costs::Costs>>,
    schedules: Src<Arc<hub_core::schedules::Schedules>>,
    projects: Src<Arc<projects::Projects>>,
    feed: Src<Arc<Result<Feed, String>>>,
    parts: Src<Arc<crate::HomeParts>>,
}

/// Every source but those that wait on another, each bounded by `wait`; the queue carries its
/// verdict once both landed.
async fn sources(s: &Shared, wait: Option<Duration>) -> Sources {
    let at = |s: &Shared| s.clone();
    let (s1, s2, s3, s4, s5, s6) = (at(s), at(s), at(s), at(s), at(s), at(s));
    let (infra, mut queue, verdict, sessions, alerts, costs, schedules, projects, feed, parts) = tokio::join!(
        source(wait, "infra", async move { s1.infra.infra().await }),
        source(wait, "queue", async move { s2.queue.queue().await }),
        source(wait, "queue-verdict", crate::queue::verdict()),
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
        source(wait, "board", crate::board::kept()),
        source(wait, "home", async move {
            s6.home.get((), crate::HomeParts::read).await
        }),
    );
    // The Queue card's Flow rows and room parts.
    if let (Some(Ok(q)), Some(Ok(v))) = (queue.as_mut(), verdict) {
        q.verdict = Some(v);
    }
    Sources {
        infra,
        queue,
        sessions: flat(sessions),
        alerts: flat(alerts),
        costs: flat(costs),
        schedules: flat(schedules),
        projects: flat(projects),
        feed: flat(feed),
        parts: flat(parts),
    }
}

/// Home over the same reads: None (reading) while one is cold, failed with the first that failed.
async fn home_of(src: &Sources) -> Src<hub_core::home::Home> {
    let q = src.queue.as_ref().and_then(|q| q.as_ref().ok());
    let inputs = match (&src.parts, &src.feed, q, &src.infra) {
        (Some(p), Some(f), Some(q), Some(Ok(i))) => p
            .clone()
            .and_then(|p| f.clone().map(|f| (p, f, q.clone(), i.clone()))),
        _ => return None,
    };
    match inputs {
        Ok((p, f, q, i)) => Some(off(move || build_home(&p, &q, &f, &i)).await),
        Err(e) => Some(Err(e)),
    }
}

/// The grid, a card per tab after the two Home cards, and the Home build it read (None while one
/// of its sources is cold): the Sessions card's Need you is the sessions Home's Needs you stands
/// for (`Home::waiting_sessions`), so the two cards come from one build and read one number
/// (ar-8059).
async fn grid(s: &Shared, wait: Option<Duration>) -> (Vec<Card>, Src<hub_core::home::Home>) {
    let src = sources(s, wait).await;
    let items = src
        .queue
        .as_ref()
        .and_then(|q| q.as_ref().ok())
        .map(|q| q.items.clone());
    // release-state waits on the queue's items. The day-log read keeps its last parse until the
    // record changes (`phone::merged_today`).
    let releases = async move {
        let items = items?;
        let read = RELEASES.get((), off(move || releases::read(&System, &items)));
        flat(source(wait, "releases-card", read).await)
    };
    let (releases, pipeline, merged, built) = tokio::join!(
        releases,
        off(hub_core::pipeline::read),
        off(hub_core::phone::merged_today),
        home_of(&src),
    );
    let waits = built
        .as_ref()
        .map(|b| b.as_ref().map(|h| h.waiting_sessions()));
    let merged = merged.ok().flatten();
    // A worker that died is a failed read, said on the Queue card, never no bottleneck.
    let pipeline = pipeline.and_then(|r| r);
    let sessions = src.sessions.as_ref();
    let grid = cards::grid(&cards::Reads {
        sessions: sessions.map(|r| {
            r.as_ref()
                .map(|r| r.rows.as_slice())
                .map_err(String::as_str)
        }),
        waits: waits.as_ref().map(|w| w.as_ref().map_err(|e| e.as_str())),
        silent: sessions
            .and_then(|r| r.as_ref().ok())
            .map_or(&[], |r| r.silent.as_slice()),
        board: src.feed.as_ref().map(board),
        queue: held(&src.queue),
        merged: merged.as_deref(),
        now: hub_core::jobs::now(),
        pipeline: Some(&pipeline),
        alerts: held(&src.alerts),
        infra: held(&src.infra),
        costs: kept(&src.costs),
        releases: kept(&releases),
        schedules: kept(&src.schedules),
        projects: kept(&src.projects),
    });
    (grid, built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_draws_work_cards_and_the_widget_every_card() {
        let mut all = home_cards(Some(Ok(hub_core::home::Home::default())));
        all.extend(cards::grid(&Default::default()));
        let tabs: Vec<_> = all.iter().map(|c| c.tab).collect();
        assert_eq!(tabs, cards::ORDER, "the widget reads every card");
        let drawn: Vec<_> = cards::site(&all, "work").iter().map(|c| c.tab).collect();
        // Over empty reads Board and Projects outrank Needs you (red first, then amber and no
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
        let drawn = page(Ok(Default::default()), Ok(&feed), Some(Ok(&projects)));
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
        assert!(all.iter().all(|c| c.unit == "reading"));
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

    #[test]
    fn a_home_that_could_not_be_read_is_no_data_on_both_cards() {
        let c = home_cards(Some(Err("fleet-sessions: timed out".into())));
        assert!(c
            .iter()
            .all(|c| c.level == hub_core::home::Level::Nodata && c.error.is_some()));
    }
}
