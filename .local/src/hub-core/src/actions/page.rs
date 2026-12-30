//! Log's Actions section described once (`view`): what could not be read, then the machinery's
//! actions in the `actions` section. hub-tui draws it with `pagedraw.rs`, agent-web with `page.js`.

use super::{Action, Gathered};
use crate::display::Shown;
use crate::table::Summary;
use crate::view::{clock, Cell, Col, Part, Row, Section, Table, Tone};

/// The search box's hint.
pub const HINT: &str = "search, or actor:shepherd verb:nudge -actor:dispatch";

/// `Action::COLUMNS`, each with when it gives way on a narrow terminal: the source first, then
/// the priority, the actor and the verb; the text takes the room left.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("when", "when", true, 1),
        Col::new("actor", "actor", false, 3),
        Col::new("verb", "verb", false, 2),
        Col::new("prio", "prio", false, 4),
        Col::new("source", "source", false, 5),
        Col::new("text", "text", false, 0).flex(20),
    ]
}

/// The section: `rows` are the page of `g.actions` the view keeps, `table` its summary, `hours`
/// the window read.
pub fn page(g: &Gathered, rows: &[&Action], table: Summary, hours: i64, now: i64) -> Section {
    let mut parts: Vec<Part> = g
        .errors
        .iter()
        .map(|e| Part::line(&format!("unread: {}", e.full()), Tone::Warn))
        .collect();
    parts.push(Part::table(Table {
        id: "actions",
        hint: HINT,
        empty: Some(Shown::note_kept(&if g.actions.is_empty() {
            format!("Nothing recorded in the last {hours}h.")
        } else {
            "No action matches.".into()
        })),
        cols: cols(),
        rows: rows.iter().map(|a| row(a, now)).collect(),
        view: Some(table),
        ..Table::default()
    }));
    Section {
        id: "actions",
        head: None,
        parts,
    }
}

fn row(a: &Action, now: i64) -> Row {
    Row::of(vec![
        Cell::tone(&clock(a.at, now), Tone::Dim),
        Cell::new(&a.actor),
        Cell::tone(&a.verb, Tone::Head),
        Cell::new(a.priority.as_deref().unwrap_or("")),
        Cell::tone(&a.source, Tone::Dim),
        text(a),
    ])
}

/// The action's text, and a Sentinel trip's triage after it, so it reads trigger -> triage -> fix;
/// the cell opens the fix's PR, else its queue record.
fn text(a: &Action) -> Cell {
    let text = a.text.full().replace(['\t', '\n'], " ");
    let Some(t) = a.triage.as_ref().filter(|t| !t.word.is_empty()) else {
        return Cell::new(&text);
    };
    Cell {
        href: t
            .pr_url
            .clone()
            .or_else(|| t.item.as_ref().map(|l| l.href())),
        ..Cell::new(&format!("{text} -> triage: {}", t.word.full()))
    }
}
