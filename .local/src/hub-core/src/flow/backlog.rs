//! Flow's backlog panel, described once for both hubs: the agent board's open rows in
//! fleet-dispatch's rank order, how each would start with its board verbs, why it ranks there and
//! what blocks it, under the snapshot's head facts. agent-web serves it over the board-joined rows
//! (`tasks::all`) with a search and a pager, the hub TUI over the snapshot's own rows
//! (`tasks::candidate_row`); each draws it with its page drawer.

use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::queue::Candidates;
use crate::table::Summary;
use crate::tasks::Row;
use crate::view::{
    BoardAt, Cell, Col, Ctl, Fold, Head, Part, Row as ViewRow, Run, Section, Table, Tone,
};

/// The panel's table: its URL prefix and its id.
pub const PRE: &str = "c";
pub const ID: &str = "qc";
/// The least room the task column gets on a narrow terminal: other columns drop until it has this.
const TASK: usize = 30; // mechanism: the page's shape on every terminal, not a per-host choice

/// The panel. `rows` are the rows shown, in rank order unless a column is picked; `view` is the
/// search and pager over them (none in the terminal, which lists the snapshot's first rows and
/// says how many it leaves out). `cands` is the snapshot, or why it could not be read.
pub fn section(
    rows: &[&Row],
    view: Option<Summary>,
    cands: Result<&Candidates, &str>,
    now: chrono::DateTime<chrono::Local>,
) -> Section {
    let mut parts = vec![];
    let (count, says, tone) = match cands {
        Ok(c) => {
            if c.urgent_blocked > 0 {
                parts.push(Part::line(
                    &format!("{} urgent blocked", c.urgent_blocked),
                    Tone::Warn,
                ));
            }
            let reasons: Vec<String> = c
                .reasons()
                .iter()
                .map(|(r, n)| format!("{r} {n}"))
                .collect();
            if !reasons.is_empty() {
                parts.push(Part::line(
                    &format!("blocked: {}", reasons.join(", ")),
                    Tone::Dim,
                ));
            }
            if !c.uncovered.is_empty() {
                let gap = c.uncovered.join(", ");
                parts.push(Part::line(
                    &format!("Worked on today, and no worker covers a row: {gap}"),
                    Tone::Warn,
                ));
            }
            let at = c.as_of(now);
            let says = (!at.is_empty()).then(|| Shown::note(&format!("as of {at}")));
            (
                Some(format!("{} auto", c.auto)),
                says,
                Tone::warn_if(c.urgent_blocked > 0, Tone::Plain),
            )
        }
        Err(e) => {
            parts.push(Part::line(&format!("No candidates: {e}"), Tone::Warn));
            (None, None, Tone::Warn)
        }
    };
    parts.push(Part::Keys {
        keys: "p promotes the selected row",
    });
    let more = match (&view, cands) {
        (None, Ok(c)) if c.more() > 0 => Some(Shown::note(&format!("+{} more", c.more()))),
        _ => None,
    };
    let empty = match &view {
        Some(v) if v.total > 0 => "No candidate matches.",
        _ => "No open board row to start.",
    };
    parts.push(Part::table(Table {
        pre: PRE,
        id: ID,
        hint: "search, or project:dotfiles",
        view,
        cols: vec![
            Col::new("order", "#", true, 0),
            Col::new("project", "project", false, 4).capped(22),
            Col::new("id", "key", false, 3).capped(16),
            Col::new("title", "task", false, 0).flex(TASK),
            Col::new("start", "start", false, 1),
            Col::new("why", "why", false, 2).capped(40),
            Col::new("blocked", "blocked", false, 5),
        ],
        rows: rows.iter().map(|r| ViewRow::of(cells(r))).collect(),
        empty: Some(Shown::note_kept(empty)),
        more,
    }));
    Section {
        id: "candidates",
        head: Some(Head {
            name: Shown::note("Candidates"),
            count,
            tone,
            says,
            fold: Some(Fold::keyed("candidates", 'C')),
        }),
        parts,
    }
}

/// A row's cells: its rank, project, id and title, how it would start (`Candidate::start_label`'s
/// words: auto in green, held in amber) carrying its board verbs, why, and each block (red on an
/// urgent row).
fn cells(r: &Row) -> Vec<Cell> {
    let start = r.start.as_ref().map_or("", |s| s.full());
    let words: Vec<&str> = start.split(' ').collect();
    let tone = if r.held() || words.contains(&"held") {
        Tone::Warn
    } else if words.first() == Some(&"auto") {
        Tone::Ok
    } else {
        Tone::Plain
    };
    let project = r.project.clone().unwrap_or_default();
    let board = BoardAt {
        profile: r.profile.clone(),
        project: project.clone(),
        owner: r.who().to_string(),
        raw: r.raw_line.clone(),
        id: r.id.clone().unwrap_or_default(),
        priority: r.priority.clone(),
        held: r.held(),
    };
    let block = if r.priority == "urgent" {
        Tone::Bad
    } else {
        Tone::Warn
    };
    vec![
        Cell::new(&r.order.map_or(String::new(), |n| n.to_string())),
        Cell {
            href: (!project.is_empty()).then(|| Link::to(Kind::Project, &project).href()),
            ..Cell::new(&project)
        },
        Cell::new(r.id.as_deref().unwrap_or("")),
        Cell::new(r.title.full()),
        Cell {
            ctl: Some(Ctl {
                board: Some(board),
                ..Ctl::new("cand", "")
            }),
            ..Cell::tone(start, tone)
        },
        Cell::tone(r.why.as_ref().map_or("", |w| w.full()), Tone::Dim),
        Cell {
            more: r
                .blocked
                .iter()
                .map(|b| Run::new(b.full(), block))
                .collect(),
            ..Cell::new(if r.blocked.is_empty() { "-" } else { "" })
        },
    ]
}
