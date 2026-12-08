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

use crate::cache::{off, ReadCache};
use crate::Shared;

/// release-state's read takes seconds and Home re-reads on every queue event, so the card keeps
/// one for half a minute; the Releases tab reads its own fresh.
static RELEASES: ReadCache<Releases, 30> = ReadCache::new("releases-card");

/// A read as the grid takes it, through any pointer the cache keeps it behind.
fn got<T: ?Sized, P: std::ops::Deref<Target = T>>(r: &Result<P, String>) -> cards::Got<'_, T> {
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
    let mut all = home_cards(home);
    all.extend(cards::grid(&cards::Reads {
        board: Some(board),
        projects,
        now: hub_core::jobs::now(),
        ..Default::default()
    }));
    cards::site(&all, "work")
}

/// `/api/overview`: the Overview's sections (`hub_core::cards::overview`), work's, the agents' and ops'
/// headline cards from the same `read` Home's grid and the widget take, Main red included (it is
/// an ops card there, not Needs you's rows).
pub async fn overview(State(s): State<Shared>) -> Json<Vec<cards::Section>> {
    let all = read(&s).await.into_iter().map(Card::drawn).collect();
    Json(cards::overview(all))
}

/// Every card, in `cards::ORDER`: Needs you and Main red, then the grid. The widget takes all of
/// it whole; the Overview and the site roots take it drawn (`Card::drawn`), each site's own
/// (`cards::site`). Home reads only Work's (`get`).
/// Each read is kept with its time (`last`), for a reader that answers in a bounded time.
pub(crate) async fn read(s: &Shared) -> Vec<Card> {
    let started = hub_core::jobs::now();
    let (grid, home) = grid(s).await;
    let mut all = home_cards(home);
    all.extend(grid);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    // Reads overlap (push, warm-up, widget, Overview): one that started earlier and landed later
    // does not replace a newer one.
    if last.as_ref().is_none_or(|(_, at)| *at <= started) {
        *last = Some((all.clone(), started));
    }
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
    let mut all = vec![Card::reading(NEEDS.0, NEEDS.1), Card::reading(RED.0, RED.1)];
    all.extend(cards::grid(&cards::Reads {
        now,
        ..Default::default()
    }));
    all
}

/// The two cards Home's read draws, as (tab, title).
const NEEDS: (&str, &str) = ("needs", "Needs you");
const RED: (&str, &str) = ("red", "Main red");

/// Needs you and Main red, from Home's read; a Home that could not be read is NO DATA on both.
fn home_cards(home: Result<hub_core::home::Home, String>) -> Vec<Card> {
    match home {
        Ok(h) => vec![cards::needs(&h), cards::main_red(&h)],
        Err(e) => vec![
            Card::failed(NEEDS.0, NEEDS.1, "", e.clone()),
            Card::failed(RED.0, RED.1, "", e),
        ],
    }
}

/// The grid, a card per tab after the two Home cards, and the Home build it read: the Sessions
/// card's Need you is the sessions Home's Needs you stands for (`Home::waiting_sessions`), so the
/// two cards come from one build and read one number (ar-8059).
async fn grid(s: &Shared) -> (Vec<Card>, Result<hub_core::home::Home, String>) {
    let (infra, mut queue, verdict, sessions, alerts, costs, schedules, projects, feed) = tokio::join!(
        s.infra.infra(),
        s.queue.queue(),
        crate::queue::verdict(),
        s.session_table.read(s),
        s.alerts.read(&s.infra),
        crate::costs::read(),
        s.schedules.read(&s.alerts),
        crate::projects::kept(),
        crate::board::kept(),
    );
    let board = board(&feed);
    // The Queue card's Flow rows and room parts.
    queue.verdict = Some(verdict);
    let items = queue.items.clone();
    // The day-log read keeps its last parse until the record changes (`phone::merged_today`). The
    // Home build waits on nothing above, so it runs here beside the slow release read.
    let (releases, pipeline, merged, built) = tokio::join!(
        RELEASES.get((), off(move || releases::read(&System, &items))),
        off(hub_core::pipeline::read),
        off(hub_core::phone::merged_today),
        crate::home_read(s),
    );
    let waits = built.as_ref().map(|h| h.waiting_sessions());
    let merged = merged.ok().flatten();
    // A worker that died is a failed read, said on the Queue card, never no bottleneck.
    let pipeline = pipeline.and_then(|r| r);
    let grid = cards::grid(&cards::Reads {
        sessions: Some(
            sessions
                .as_ref()
                .map(|r| r.rows.as_slice())
                .map_err(String::as_str),
        ),
        waits: Some(waits.as_ref().map_err(|e| e.as_str())),
        silent: sessions.as_ref().map_or(&[], |r| r.silent.as_slice()),
        board: Some(board),
        queue: Some(Ok(&queue)),
        merged: merged.as_deref(),
        now: hub_core::jobs::now(),
        pipeline: Some(&pipeline),
        alerts: Some(alerts.as_ref().map_err(String::as_str)),
        infra: Some(Ok(&infra)),
        costs: got(&costs),
        releases: got(&releases),
        schedules: got(&schedules),
        projects: got(&projects),
    });
    (grid, built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_draws_work_cards_and_the_widget_every_card() {
        let mut all = home_cards(Ok(hub_core::home::Home::default()));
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

    #[test]
    fn a_home_that_could_not_be_read_is_no_data_on_both_cards() {
        let c = home_cards(Err("fleet-sessions: timed out".into()));
        assert!(c
            .iter()
            .all(|c| c.level == hub_core::home::Level::Nodata && c.error.is_some()));
    }
}
