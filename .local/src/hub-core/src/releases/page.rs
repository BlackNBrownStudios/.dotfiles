//! The Releases Apps page described once (`view`): the tab's question, the snapshot's summary and age, the channels it
//! could not read, the apps table, how full each history column is and the Release runs count, in
//! the `table` section. hub-tui draws it with `pagedraw.rs`, agent-web with `page.js`; an opened
//! app's page, Flow and Flags are still drawn by each hub.

use agent_core::fmt::age;

use super::{blank, App, Releases, STALE_SECS};
use crate::count_line::CountLine;
use crate::display::Shown;
use crate::table::View;
use crate::view::{clock, Cell, Col, Fold, Go, Head, How, Part, Row, Run, Section, Table, Tone};

/// The search box's hint.
pub const HINT: &str = "search, or stage:alpha channel:prod status:drift";
/// What a row's click names: the app whose page opens (`links::Kind::App`).
pub const OPEN: &str = "app";

/// How the page is viewed: the apps table's view, the Release runs count (None until the builds
/// read has answered), and now.
#[derive(Debug, Default, Clone)]
pub struct Opts<'a> {
    pub apps: View,
    pub runs: Option<&'a CountLine>,
    pub now: i64,
}

/// `App::COLUMNS` less `channel` and `id`, which filter without a column (the app's page says
/// them). Narrow, LAST DEPLOY (blank until a recorder writes) goes first, then RELEASED.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("project", "app", false, 0).grows(16, 26),
        // `draft`, `alpha`: the ladder's longest word.
        Col::new("stage", "stage", false, 4).capped(5),
        Col::new("live", "deployed", false, 3).grows(16, 28),
        Col::new("status", "status", false, 1).capped(10),
        // `Partial outage: chat`; more names clip, the app's page lists them.
        Col::new("checks", "checks", false, 2).capped(22),
        // `2 not read, 4 ok, 1 released`.
        Col::new("channels", "channels", false, 5).capped(28),
        // `v1.19.0 10-27 15:02`; a longer build tag clips.
        Col::new("released", "released", false, 6).capped(24),
        // `10-26 15:02 fail`.
        Col::new("last_deploy", "last deploy", false, 7).capped(16),
    ]
}

/// The Apps page: one `table` section.
pub fn page(s: &Releases, o: &Opts) -> Vec<Section> {
    let (rows, summary) = o.apps.summary(&s.apps);
    let stale = s.stale(o.now);
    let count = if summary.shown == summary.total {
        summary.total.to_string()
    } else {
        format!("{} of {}", summary.shown, summary.total)
    };
    let head = Head {
        name: Shown::title("Apps"),
        count: Some(count),
        tone: Tone::warn_if(stale || !s.gaps.is_empty(), Tone::Plain),
        says: Some(s.question.clone()).filter(|q| !q.is_empty()),
        fold: None,
    };
    let empty = if s.apps.is_empty() {
        "No apps."
    } else {
        "No app matches."
    };
    let mut parts = lead(s, o.now, stale);
    parts.push(Part::table(Table {
        pre: "",
        id: "rel",
        hint: HINT,
        head: None,
        view: Some(summary),
        cols: cols(),
        rows: rows.iter().map(|a| row(a)).collect(),
        empty: Some(Shown::note_kept(empty)),
        more: None,
    }));
    parts.extend(foot(s, o.runs));
    vec![Section {
        id: "table",
        head: Some(head),
        parts,
    }]
}

/// The lines over the table: the summary and its age, the stale line, what could not be read.
fn lead(s: &Releases, now: i64, stale: bool) -> Vec<Part> {
    let mut said = vec![Run::new(s.summary.full(), Tone::Head)];
    if s.at > 0 {
        said.push(Run::new(
            &format!("refreshed {} ({} ago)", clock(s.at, now), age(now - s.at)),
            Tone::warn_if(stale, Tone::Dim),
        ));
    }
    let mut parts = vec![Part::Line { runs: said }];
    if stale {
        parts.push(Part::line(
            &format!(
                "Snapshot taken {} ago, older than the collector's cadence ({}).",
                age(now - s.at),
                age(STALE_SECS)
            ),
            Tone::Warn,
        ));
    }
    parts.extend(Part::lines([s.gaps.full()], Tone::Warn));
    for e in &s.errors {
        parts.push(Part::line(&format!("unread: {}", e.full()), Tone::Warn));
    }
    parts
}

/// The lines under the table: how full each history column is, then the Release runs count. The
/// runs live on Infra's Runs under `release:*`; the page ends in their linked count.
fn foot(s: &Releases, runs: Option<&CountLine>) -> Vec<Part> {
    let mut parts = vec![];
    if !s.coverage.is_empty() {
        parts.push(Part::Fold {
            fold: Fold::web("rel-coverage"),
            name: Shown::title("Coverage"),
            parts: vec![Part::line(s.coverage.full(), Tone::Plain)],
        });
    }
    parts.push(match runs {
        Some(c) => Part::Line {
            runs: vec![Run {
                tone: Tone::level(c.level),
                ..Run::link(c.says(), c.href.clone())
            }],
        },
        None => Part::line("Release runs: reading...", Tone::Dim),
    });
    parts
}

/// A cell whose words say the fact is absent (`BLANKS`) is dim; the rest take `tone`.
fn said(text: &str, tone: Tone) -> Cell {
    Cell::tone(text, if blank(text) { Tone::Dim } else { tone })
}

/// One app: its name links to its Projects card, a click on the rest opens its page.
fn row(a: &App) -> Row {
    let stage = if a.stage.is_empty() {
        Cell::tone("-", Tone::Dim)
    } else {
        Cell::tone(&a.stage, Tone::level(a.stage_level))
    };
    // `no check` is the blank; `not read` is a failed read and keeps its amber.
    let checks = a.checks.says.full();
    let checks = if checks == "no check" {
        Cell::tone(checks, Tone::Dim)
    } else {
        Cell::tone(checks, Tone::level(a.checks.level))
    };
    // The app's word is its verdict: ok is green here, where every other cell's ok is plain.
    let status = match Tone::level(a.level) {
        Tone::Plain => Tone::Ok,
        t => t,
    };
    Row {
        go: Some(Go {
            key: OPEN,
            pick: a.project.clone(),
            how: How::Set,
        }),
        ..Row::of(vec![
            Cell {
                href: crate::table::Row::link(a, "project").map(|l| l.href()),
                ..Cell::new(&a.project)
            },
            Cell {
                tip: Some(a.stage_text.clone()),
                ..stage
            },
            said(a.live_text.full(), Tone::Plain),
            Cell::tone(a.status_text.full(), status),
            checks,
            Cell::tone(
                a.channels_text.full(),
                Tone::warn_if(a.unread > 0, Tone::Plain),
            ),
            said(a.released_text.full(), Tone::Plain),
            said(a.last_deploy_text.full(), Tone::level(a.deploy_level)),
        ])
    }
}

#[cfg(test)]
mod tests;
