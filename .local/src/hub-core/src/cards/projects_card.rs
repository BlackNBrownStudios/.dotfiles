//! The Projects card: the board count the bar's Projects chip draws, then the lab projects.

use agent_core::board_count::BoardCount;

use super::*;

/// Projects: the agent rows not started and the groups they fall in, the bar's Projects chip
/// (`agent_core::board_count::BoardCount`, counted once by notes), then the lab projects and which
/// have work in flight. What the human must do is Needs you's fact; On you here is the rows held
/// up by it. The per-project hot count is the Projects tab's.
pub fn projects(p: &crate::projects::Projects) -> Card {
    let cards = &p.cards;
    let mut c = Card::new(
        "projects",
        "Projects",
        "agent rows not started, by why they wait (the board feed), and the lab projects (notes \
         projects --stats); growing is the projects whose board filed more points than it closed \
         in the last 7 days (day-log)",
    );
    c = with_board(c, p.board.as_ref())
        .part("Lab projects", cards.len(), Level::Ok)
        .part(
            "In flight",
            cards.iter().filter(|c| c.in_flight()).count(),
            Level::Ok,
        )
        .part(
            "Sprints",
            cards
                .iter()
                .filter(|c| crate::projects::sprint_says(c).is_some())
                .count(),
            Level::Ok,
        );
    // The board's growth, per project (`board_flow`): left out when no day-log record carries
    // points, since a count of none read is not a count of zero.
    if cards.iter().any(|c| c.board_7d.is_some()) {
        let n = cards.iter().filter(|c| c.growing()).count();
        c = c.part("Growing", n, lvl(n, Level::Warn));
    }
    // Every project counted is one green: a bar of one segment would repeat the big number.
    c.level = worst(0, 0, cards.len());
    if p.board.as_ref().is_none_or(|b| b.sorted.is_none()) && c.level == Level::Ok {
        c.level = Level::Warn;
    }
    if !p.errors.is_empty() {
        c.error = Some(Shown::note(&crate::display::Shown::joined(&p.errors, "; ")));
        if c.level == Level::Ok {
            c.level = Level::Warn;
        }
    }
    let mut look: Vec<_> = cards.iter().filter(|c| c.in_flight()).collect();
    look.sort_by_key(|a| std::cmp::Reverse(a.running.len()));
    c.list(
        "In flight",
        look.into_iter().map(|p| {
            let sub = match p.running.len() {
                0 => "none running".to_string(),
                n => format!("{n} running"),
            };
            row(
                p.project.clone(),
                sub,
                Level::Ok,
                Some(Link::to(crate::links::Kind::Project, p.project.clone())),
            )
        }),
    )
}

/// The board's one count on the card: the total as its headline, then each group the bar's chip
/// draws, Stuck only when there are any. A board not read is `?`, and groups dispatch could not
/// sort are left out, never 0; either way a warn row says why.
fn with_board(mut c: Card, board: Option<&BoardCount>) -> Card {
    c.big = Shown::note(&board.map_or("?".into(), |b| b.open.to_string()));
    c.unit = "not started".into();
    let Some(s) = board.and_then(|b| b.sorted.as_ref()) else {
        let why = match board {
            None => "board not read",
            Some(b) => b.why.as_deref().unwrap_or("groups not sorted"),
        };
        return c.first([row(why, "", Level::Warn, None)]);
    };
    c = c
        .part("Next", s.next, Level::Ok)
        .part("Planned", s.planned, Level::Ok)
        .part("Scheduled", s.scheduled, Level::Ok)
        .part("On you", s.human, Level::Ok);
    if s.stuck > 0 {
        c = c.part("Stuck", s.stuck, Level::Warn);
    }
    c
}
