//! `/api/home/cards`: Home's status cards (`hub_core::cards`) in `cards::ORDER`, the work site's
//! only (`cards::home`: Needs you from Home's read, then Board and Projects), each from its tab's
//! own kept read, so a card and its tab show the same numbers; it runs only those readers (`get`).
//! The widget, the push and the Overview read every card (`read`: Needs you, Main red, then the
//! grid, one card per tab and Done today, ten readers). It is its own read beside `/api/home`
//! because it adds a Home build (`home_read`, the build `/api/home` and the badge each run) and
//! the projects gather, and Home's Needs you table must not wait on them. The Board card maps the
//! board Home itself keeps (`HomeParts`), so the grid adds no `notes board` read.

use axum::extract::State;
use axum::Json;
use hub_core::cards::{self, Card};
use hub_core::projects;
use hub_core::releases::{self, Releases};
use hub_core::session_actions::System;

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
    let (home, parts, projects) = tokio::join!(
        crate::home_read(&s),
        s.home.get((), crate::HomeParts::read),
        crate::projects::GATHERED.get((), off(projects::gather)),
    );
    let board = match &parts {
        Ok(p) => p.board.as_ref().map_err(String::as_str),
        Err(e) => Err(e.as_str()),
    };
    Json(
        page(home, board, got(&projects))
            .into_iter()
            .map(Card::drawn)
            .collect(),
    )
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
    cards::home(all)
}

/// `/api/overview`: the Overview's sections (`hub_core::cards::overview`), work's, the agents' and ops'
/// headline cards from the same `read` Home's grid and the widget take, Main red included (it is
/// an ops card there, not Needs you's rows).
pub async fn overview(State(s): State<Shared>) -> Json<Vec<cards::Section>> {
    let all = read(&s).await.into_iter().map(Card::drawn).collect();
    Json(cards::overview(all))
}

/// Every card, in `cards::ORDER`: Needs you and Main red, then the grid. The widget and the
/// Overview take all of it, and `/api/home/cards` sends Home's (`cards::home`).
pub(crate) async fn read(s: &Shared) -> Vec<Card> {
    let (grid, home) = grid(s).await;
    let mut all = home_cards(home);
    all.extend(grid);
    all
}

/// Needs you and Main red, from Home's read; a Home that could not be read is NO DATA on both.
fn home_cards(home: Result<hub_core::home::Home, String>) -> Vec<Card> {
    match home {
        Ok(h) => vec![cards::needs(&h), cards::main_red(&h)],
        Err(e) => vec![
            Card::failed("needs", "Needs you", "", e.clone()),
            Card::failed("red", "Main red", "", e),
        ],
    }
}

/// The grid, a card per tab after the two Home cards, and the Home build it read: the Sessions
/// card's Need you is the sessions Home's Needs you stands for (`Home::waiting_sessions`), so the
/// two cards come from one build and read one number (ar-8059).
async fn grid(s: &Shared) -> (Vec<Card>, Result<hub_core::home::Home, String>) {
    let (infra, mut queue, verdict, sessions, alerts, costs, schedules, projects, home) = tokio::join!(
        s.infra.infra(),
        s.queue.queue(),
        crate::queue::verdict(),
        s.session_table.read(s),
        s.alerts.read(&s.infra),
        crate::costs::read(),
        s.schedules.read(&s.alerts),
        crate::projects::GATHERED.get((), off(projects::gather)),
        s.home.get((), crate::HomeParts::read),
    );
    let board = match &home {
        Ok(p) => p.board.as_ref().map_err(String::as_str),
        Err(e) => Err(e.as_str()),
    };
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
        let drawn: Vec<_> = cards::home(all).iter().map(|c| c.tab).collect();
        assert_eq!(
            drawn,
            ["needs", "board", "projects"],
            "work's Home draws work's cards, Needs you first; Main red is Needs you's red rows"
        );
    }

    #[test]
    fn home_reads_every_card_it_draws() {
        let (feed, projects) = Default::default();
        let drawn = page(Ok(Default::default()), Ok(&feed), Some(Ok(&projects)));
        let tabs: Vec<_> = drawn.iter().map(|c| c.tab).collect();
        assert_eq!(tabs, ["needs", "board", "projects"]);
        for c in &drawn {
            assert_ne!(c.unit, "reading", "{}: Home's read leaves it out", c.tab);
        }
    }

    #[test]
    fn a_home_that_could_not_be_read_is_no_data_on_both_cards() {
        let c = home_cards(Err("fleet-sessions: timed out".into()));
        assert!(c
            .iter()
            .all(|c| c.level == hub_core::home::Level::Nodata && c.error.is_some()));
    }
}
