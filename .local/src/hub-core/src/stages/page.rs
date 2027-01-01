//! Projects' Ladder, described once (`view`): the gate, filer and kinds tiles, the doc, Projects
//! by stage and the Requirements, with every column, word and tone written here; hub-tui's
//! `pagedraw.rs` and agent-web's `page.js` only draw them. Each table keeps its own view keys
//! (`l`, `r`) because the project list keeps the plain ones; the terminal's keys stay its own.

use agent_core::fmt::dash;

use super::{doc_name, Ladder, Project, Requirement};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::table::View;
use crate::view::{Cell, Col, Head, Part, Row, Run, Section, Table, Tile, Tone};
use crate::vocab::{self, HUMAN, NOT_YET};

/// Projects by stage: its view keys' prefix, its element id and its search box's hint.
pub const PROJECTS_PRE: &str = "l";
pub const PROJECTS_ID: &str = "p-lad";
pub const PROJECTS_HINT: &str = "search, or stage:dev type:game";

/// The Requirements: the same three.
pub const REQS_PRE: &str = "r";
pub const REQS_ID: &str = "p-req";
pub const REQS_HINT: &str = "search, or stage:prod check:human applies:game";

/// The project page's inner tab a project row opens.
const STAGE_TAB: &str = "stage";

/// The gate, the filer and the kinds as state tiles (ui.md rule 8), the doc they read, then
/// Projects by stage under `view`, failing first.
pub fn projects_page(l: &Ladder, view: &View) -> Section {
    let (shown, t) = view.summary(&l.projects);
    let empty = if l.projects_says.is_empty() {
        "No project is at dev or later."
    } else {
        l.projects_says.full()
    };
    Section {
        id: "stages",
        head: None,
        parts: vec![
            Part::Tiles { tiles: tiles(l) },
            Part::line(&format!("Read from: {}", doc_name()), Tone::Plain),
            Part::table(Table {
                pre: PROJECTS_PRE,
                id: PROJECTS_ID,
                hint: PROJECTS_HINT,
                head: Some(Head {
                    count: Some(t.count()),
                    ..Head::new(
                        "Projects by stage",
                        if l.failing > 0 {
                            Tone::Bad
                        } else {
                            Tone::Plain
                        },
                        None,
                    )
                }),
                cols: project_cols(),
                rows: shown.into_iter().map(project_row).collect(),
                empty: Some(Shown::note_kept(empty)),
                view: Some(t),
                ..Table::default()
            }),
        ],
    }
}

/// The gate, the filer (linking its schedule) and the kinds, each a state tile.
fn tiles(l: &Ladder) -> Vec<Tile> {
    let filer = Link::to(Kind::Schedule, "project-index").href();
    vec![
        Tile::state(
            vocab::tile("gate"),
            l.gate_level.into(),
            l.gate_says.full(),
            None,
        ),
        Tile::state(
            vocab::tile("filer"),
            l.filer_level.into(),
            l.filer_says.full(),
            Some(filer),
        ),
        Tile::state(
            vocab::tile("kinds"),
            l.kinds_level.into(),
            l.kinds_says.full(),
            None,
        ),
    ]
}

/// Projects by stage's columns, the name kept longest on a narrow screen.
fn project_cols() -> Vec<Col> {
    vec![
        Col::new("project", "project", false, 0).capped(28),
        Col::new("type", "type", false, 6),
        Col::new("stage", "stage", false, 2),
        Col::new("next", "next", false, 4),
        Col::new("met", "met", true, 3),
        Col::new("failing", "failing", true, 1),
        Col::new("filed", "filed", true, 5),
    ]
}

/// A project: its name opens its Stage page, then its target stage's counts. A check that could
/// not run says so in red, never zero; a failing count is red, the not-yet rows beside it a TODO,
/// never a failure.
fn project_row(r: &Project) -> Row {
    let next = r.next.full();
    let failing = match &r.error {
        Some(e) => Cell {
            tip: Some(e.clone()),
            ..Cell::tone(super::NOT_READ, Tone::Bad)
        },
        None => Cell {
            tip: Some(Shown::note_kept(&format!(
                "{} failing, {} not yet (TODO), {} human",
                r.fail, r.todo, r.human
            ))),
            more: (r.todo > 0)
                .then(|| Run::new(&format!("{} todo", r.todo), Tone::Dim))
                .into_iter()
                .collect(),
            ..Cell::tone(
                &r.fail.to_string(),
                if r.fail > 0 { Tone::Bad } else { Tone::Plain },
            )
        },
    };
    let met = Cell {
        tip: r.error.is_none().then(|| {
            Shown::note_kept(&format!(
                "{} of {} checked rows of {} pass",
                r.met,
                r.total,
                dash(next)
            ))
        }),
        ..Cell::new(dash(r.met_says.full()))
    };
    Row {
        key: Some(r.key()),
        ..Row::of(vec![
            Cell {
                tip: Some(Shown::note_kept(&r.key())),
                href: Some(Link::to(Kind::Project, format!("{}/{STAGE_TAB}", r.key())).href()),
                ..Cell::new(&r.project)
            },
            Cell::new(dash(r.kind.as_deref().unwrap_or(""))),
            Cell::new(dash(&r.stage)),
            Cell::new(dash(r.next.text())),
            met,
            failing,
            Cell {
                tip: Some(Shown::note_kept("filed by the nightly pass: open/closed")),
                ..Cell::new(dash(r.filed_says.full()))
            },
        ])
    }
}

/// The Requirements of every stage under `view`, stages.md's own table.
pub fn requirements_page(l: &Ladder, view: &View) -> Section {
    let (shown, t) = view.summary(&l.requirements);
    let empty = if l.requirements_says.is_empty() {
        "stages.md has no Requirements rows."
    } else {
        l.requirements_says.full()
    };
    Section {
        id: "requirements",
        head: None,
        parts: vec![Part::table(Table {
            pre: REQS_PRE,
            id: REQS_ID,
            hint: REQS_HINT,
            head: Some(Head {
                count: Some(t.count()),
                ..Head::new("Requirements", Tone::Plain, None)
            }),
            cols: vec![
                Col::new("stage", "stage", false, 0),
                Col::new("applies", "applies", false, 2),
                Col::new("requirement", "requirement", false, 0).clamped(20),
                Col::new("check", "check", false, 1),
                Col::new("by", "by", false, 3),
            ],
            rows: shown.into_iter().map(requirement_row).collect(),
            empty: Some(Shown::note_kept(empty)),
            view: Some(t),
            ..Table::default()
        })],
    }
}

/// A requirement: its check kind as the doc's word (a human one amber, a not-yet one dim), the
/// check itself on hover.
fn requirement_row(r: &Requirement) -> Row {
    let tone = match &*r.check_kind {
        HUMAN => Tone::Warn,
        NOT_YET => Tone::Dim,
        _ => Tone::Plain,
    };
    Row::of(vec![
        Cell::new(&r.stage),
        Cell::new(&r.applies.join(" ")),
        Cell::new(r.requirement.full()),
        Cell {
            tip: Some(r.check.clone()),
            ..Cell::tone(&r.check_kind, tone)
        },
        Cell::new(dash(&r.skills.join(" "))),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vocab::Level;

    fn ladder() -> Ladder {
        let p = |name: &str, fail: u32, error: Option<&str>, state: &'static str| Project {
            project: name.into(),
            profile: "bnb".into(),
            stage: "dev".into(),
            next: Shown::next("alpha"),
            fail,
            todo: 2,
            error: error.map(Shown::note),
            state: state.into(),
            met_says: Shown::chip("3/5"),
            filed_says: Shown::chip("2/1"),
            ..Default::default()
        };
        Ladder {
            projects: vec![
                p("busy", 2, None, "failing"),
                p("odd", 0, Some("no stage"), "not read"),
            ],
            requirements: vec![Requirement {
                stage: "prod".into(),
                applies: vec!["game".into(), "store".into()],
                requirement: Shown::note("Store page signed off"),
                check: Shown::note_kept("human"),
                check_kind: HUMAN.into(),
                ..Default::default()
            }],
            gate_says: Shown::note("report only until 2026-11-19"),
            gate_level: Level::Warn,
            failing: 2,
            ..Default::default()
        }
    }

    fn table(s: &Section) -> &Table {
        s.parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .expect("a table")
    }

    #[test]
    fn the_ladder_is_its_tiles_the_doc_and_projects_failing_first_each_opening_its_stage_page() {
        let s = projects_page(&ladder(), &View::default());
        let Part::Tiles { tiles } = &s.parts[0] else {
            panic!("tiles first: {:?}", s.parts[0]);
        };
        let labels: Vec<&str> = tiles.iter().map(|t| t.label.full()).collect();
        assert_eq!(labels, ["GATE", "FILER", "KINDS"]);
        assert_eq!((tiles[0].value.full(), tiles[0].tone), ("warn", Tone::Warn));
        assert!(tiles[1].href.is_some(), "the filer opens its schedule");
        let t = table(&s);
        let h = t.head.as_ref().unwrap();
        assert_eq!(
            (h.name.full(), h.count.as_deref(), h.tone),
            ("Projects by stage", Some("2"), Tone::Bad)
        );
        let busy = &t.rows[0];
        assert_eq!(busy.key.as_deref(), Some("bnb/busy"));
        assert_eq!(
            busy.cells[0].href.as_deref(),
            Some(Link::to(Kind::Project, "bnb/busy/stage").href().as_str())
        );
        assert_eq!(
            (busy.cells[5].value.as_str(), busy.cells[5].tone),
            ("2", Tone::Bad)
        );
        assert_eq!(busy.cells[5].more[0].text.full(), "2 todo");
        let odd = &t.rows[1];
        assert_eq!(
            (odd.cells[5].value.as_str(), odd.cells[4].value.as_str()),
            (super::super::NOT_READ, "3/5")
        );
        // NEGATIVE CONTROL: nothing failing, a plain head.
        let calm = Ladder {
            failing: 0,
            ..ladder()
        };
        let s = projects_page(&calm, &View::default());
        assert_eq!(table(&s).head.as_ref().unwrap().tone, Tone::Plain);
    }

    #[test]
    fn a_requirement_says_its_check_kind_in_its_tone_and_the_check_on_hover() {
        let s = requirements_page(&ladder(), &View::default());
        let t = table(&s);
        let check = &t.rows[0].cells[3];
        assert_eq!((check.value.as_str(), check.tone), (HUMAN, Tone::Warn));
        assert_eq!(check.tip.as_ref().map(Shown::full), Some("human"));
        assert_eq!(t.rows[0].cells[1].value, "game store");
        let none = Ladder {
            requirements: vec![],
            ..ladder()
        };
        let s = requirements_page(&none, &View::default());
        assert_eq!(
            table(&s).empty.as_ref().map(Shown::full),
            Some("stages.md has no Requirements rows.")
        );
    }
}
