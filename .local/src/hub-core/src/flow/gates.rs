//! Flow's intake link panel described once for both hubs: the last hours of the intake record, then
//! the gates on new agent rows. The registry rows (intake and queue settings) are the Settings
//! tab's own mechanism and are read, not copied: a `settings-group` control says where each hub
//! draws them with its Settings drawer. The writers (a setting, a board's switch) go through the
//! action table, reached by the hubs' controls.

use fleet_base::clock;

use crate::display::Shown;
use crate::intake_trace::Hour;
use crate::settings_page::ProjectRow;
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Flip, Head, Part, Row, Section, Table, Tone};

pub const HOURS_ID: &str = "intake-hours";
pub const GATES_ID: &str = "intake-gates";
pub const BOARDS_ID: &str = "flow-gb";
pub const BOARDS_PRE: &str = "gb";
pub const BOARDS_HINT: &str = "search, or intake:paused";

/// A board's intake switch and its inbox switch; `flip.to` is the state a click commits (`true`:
/// open, or on).
pub const INTAKE_SWITCH: &str = "gate-intake";
pub const INBOX_SWITCH: &str = "gate-inbox";

const COUNTED: &str = "Each line counts once per column, in the hour it first did that.";

fn figure(n: usize, warn: bool) -> Cell {
    Cell::tone(
        &n.to_string(),
        match (n, warn) {
            (0, _) => Tone::Dim,
            (_, true) => Tone::Warn,
            _ => Tone::Plain,
        },
    )
}

/// The last hours, newest first; the head sums the hours shown.
pub fn hours(hours: &[Hour], errors: &[Shown]) -> Section {
    let sum = |f: fn(&Hour) -> usize| hours.iter().map(f).sum::<usize>();
    let mut parts: Vec<Part> = errors
        .iter()
        .map(|e| Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Intake", crate::reading::NOT_READ, Tone::Bad)
                    .noted(e.full()),
            ],
        })
        .collect();
    parts.push(Part::table(Table {
        id: HOURS_ID,
        cols: vec![
            Col::new("hour", "hour", false, 0),
            Col::new("came_in", "came in", true, 5),
            Col::new("admitted", "admitted", true, 4),
            Col::new("refused", "refused", true, 1),
            Col::new("started", "started", true, 3),
            Col::new("done", "done", true, 2),
        ],
        rows: hours
            .iter()
            .map(|h| {
                Row::of(vec![
                    Cell::new(&clock::local_clock(h.at)),
                    figure(h.came_in, false),
                    figure(h.admitted, false),
                    figure(h.refused, true),
                    figure(h.started, false),
                    figure(h.done, false),
                ])
            })
            .collect(),
        empty: Some(Shown::note_kept("No hour in the intake record.")),
        ..Table::default()
    }));
    parts.push(Part::line(COUNTED, Tone::Plain));
    Section {
        id: HOURS_ID,
        head: Some(Head {
            name: Shown::name(&format!("Last {} hours", hours.len())),
            count: Some(format!(
                "{} in, {} done",
                sum(|h| h.came_in),
                sum(|h| h.done)
            )),
            tone: Tone::warn_if(sum(|h| h.refused) > 0, Tone::Plain),
            says: None,
            fold: None,
        }),
        parts,
    }
}

fn switch(name: &'static str, r: &ProjectRow, on: bool) -> Ctl {
    Ctl {
        flip: Some(Flip {
            to: !on,
            confirm: false,
        }),
        ..Ctl::new(name, &r.label())
    }
}

/// One board's intake and inbox words, each with the switch that flips it.
fn board(r: &ProjectRow) -> Row {
    let (open, on) = (r.intake == "open", r.inbox == "on");
    let state = |text: &str, ok: bool, ctl: Ctl| Cell {
        ctl: Some(ctl),
        ..Cell::tone(text, Tone::warn_if(!ok, Tone::Plain))
    };
    Row::of(vec![
        Cell::tone(&r.label(), Tone::Head),
        state(&r.intake, open, switch(INTAKE_SWITCH, r, open)),
        state(&r.inbox, on, switch(INBOX_SWITCH, r, on)),
    ])
}

/// Each board's own intake and inbox switch: paused takes no new agent row, only your own words;
/// inbox off leaves its inbox lines waiting for inbox-triage.
pub fn boards(rows: &[&ProjectRow], total: usize, view: Option<Summary>) -> Table {
    // A hub that passes fewer rows than there are (the terminal's paused or off cut, no view) says so.
    let empty = if view.is_none() && total > rows.len() {
        format!("None of the {total} boards is paused or off.")
    } else {
        "No board is set up.".to_string()
    };
    Table {
        pre: BOARDS_PRE,
        id: BOARDS_ID,
        hint: BOARDS_HINT,
        view,
        cols: vec![
            Col::new("project", "project", false, 0),
            Col::new("intake", "intake", false, 1),
            Col::new("inbox", "inbox", false, 2),
        ],
        rows: rows.iter().map(|r| board(r)).collect(),
        empty: Some(Shown::note_kept(&empty)),
        ..Table::default()
    }
}

/// The gates: the boards (`total` of them before any view), or why they
/// were not read.
pub fn gates(
    rows: &[&ProjectRow],
    total: usize,
    error: Option<&Shown>,
    view: Option<Summary>,
) -> Section {
    let part = match error {
        Some(why) => Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Projects", crate::reading::NOT_READ, Tone::Bad)
                    .noted(&format!("Projects: {}", why.full())),
            ],
        },
        None => Part::table(boards(rows, total, view)),
    };
    Section {
        id: GATES_ID,
        head: Some(Head {
            count: error.is_none().then(|| format!("{total} boards")),
            ..Head::new("Gates", Tone::Plain, None)
        }),
        parts: vec![part],
    }
}

#[cfg(test)]
mod tests;
