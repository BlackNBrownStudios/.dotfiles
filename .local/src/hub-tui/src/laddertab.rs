//! Projects' Ladder inner tab (stages.md at a glance) and Coverage under it, as
//! `hub_core::stages::page` and `hub_core::departments::page` describe them (the page agent-web
//! draws): the Gate, Filer and Kinds tiles, Projects by stage (each staged project against its
//! target stage, failing first), the Requirements of every stage, then Coverage. `t` moves the
//! keys from table to table, which take the shared table keys; Enter on a project opens its Stage
//! page, on a product its page; Esc clears the view and then goes back to the list. This file
//! reads nothing.

use hub_core::departments::page::{coverage_page, COVERAGE_ID};
use hub_core::departments::Coverage;
use hub_core::stages::page::{projects_page, requirements_page, PROJECTS_ID, REQS_ID};
use hub_core::stages::{Ladder, Project, Requirement};
use hub_core::view::Section;
use hub_core::vocab::Level;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::Line;

use crate::datatable::Took;
use crate::fmt::Palette;
use crate::pagedraw::{Draw, Keyed};
use crate::projtab::ProjView;
use crate::tasktab::TaskView;

/// Each table's keys when it has them: what Enter opens and where `t` moves them first, since a
/// narrow pane clips the shared table keys after them.
const PROJECTS_KEYS: &str =
    "Enter its Stage page  t requirements  / query  f state  s/S sort  x clear";
const REQS_KEYS: &str = "t coverage  / query  f state  s/S sort  x clear";
const COVERAGE_KEYS: &str = "Enter its page  t projects  / query  f state  s/S sort  x clear";

/// What each part says before its first read.
const READING_LADDER: &str = "Projects by stage  reading the nightly stage pass";
const READING_COVERAGE: &str = "Coverage  reading the department stores";

/// The keys of the Ladder: `t` moves them to the next table (Coverage's are `ckey`), the shared
/// table keys and moves go to the one that has them, Enter opens a project's Stage page, Esc
/// clears the view and then goes back to the list. False for a key it does not take.
impl ProjView {
    pub fn lkey(
        &mut self,
        tv: &mut TaskView,
        k: KeyEvent,
        cards: &[hub_core::projects::Card],
        l: &Ladder,
        page: usize,
    ) -> bool {
        let took = if self.lreqs {
            let n = self.rv.view.apply(&l.requirements).len();
            self.rv.key::<Requirement>(k.code) != Took::No || self.rv.moves(k, n, page)
        } else {
            let n = self.lv.view.apply(&l.projects).len();
            self.lv.key::<Project>(k.code) != Took::No || self.lv.moves(k, n, page)
        };
        if took {
            return true;
        }
        let table = if self.lreqs {
            &mut self.rv
        } else {
            &mut self.lv
        };
        match k.code {
            // Requirements hands the keys on to Coverage, which hands them back (`ckey`).
            KeyCode::Char('t') => (self.lreqs, self.cfocus) = (!self.lreqs, self.lreqs),
            KeyCode::Enter if !self.lreqs => {
                let shown = self.lv.view.apply(&l.projects);
                if let Some(r) = shown.get(self.lv.sel.min(shown.len().saturating_sub(1))) {
                    let key = format!("{}/stage", r.key());
                    self.lfocus = false;
                    self.go(tv, cards, &key);
                }
            }
            KeyCode::Esc if !table.is_default() => table.clear(),
            KeyCode::Esc => self.lfocus = false,
            _ => return false,
        }
        true
    }
}

/// A line's style by its level: plain when ok, as agent-web draws it.
pub(crate) fn tone(l: Level, p: Palette) -> Style {
    match l {
        Level::Bad => p.bad(),
        Level::Warn => p.warn(),
        Level::Ok => Style::default(),
        Level::Neutral => p.dim(),
    }
}

/// The Ladder then Coverage, each table as its page describes it under its own view, the one
/// with the keys drawn whole with its cursor; and the line the cursor is on. A part not read yet
/// says it is reading.
pub fn page(
    l: Option<&Ladder>,
    c: Option<&Coverage>,
    pv: &ProjView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let (id, dt, keys) = if pv.cfocus {
        (COVERAGE_ID, &pv.cv, COVERAGE_KEYS)
    } else if pv.lreqs {
        (REQS_ID, &pv.rv, REQS_KEYS)
    } else {
        (PROJECTS_ID, &pv.lv, PROJECTS_KEYS)
    };
    let draw = Draw {
        cursor: Some((id, dt.sel)),
        keyed: Some(Keyed {
            id,
            typing: dt.typing.as_deref(),
            keys,
        }),
        ..Draw::plain(p, w)
    };
    let parts: [(Option<Vec<Section>>, &str); 2] = [
        (
            l.map(|l| {
                vec![
                    projects_page(l, &pv.lv.view),
                    requirements_page(l, &pv.rv.view),
                ]
            }),
            READING_LADDER,
        ),
        (
            c.map(|c| vec![coverage_page(c, &pv.cv.view)]),
            READING_COVERAGE,
        ),
    ];
    let (mut out, mut at) = (vec![], None);
    for (sections, reading) in parts {
        match sections {
            Some(s) => {
                let (mut lines, _) = draw.page(&s);
                if let Some(r) = draw.at.take() {
                    at = Some(out.len() + r);
                }
                out.append(&mut lines);
            }
            None => out.extend([Line::styled(reading, p.dim()), Line::raw("")]),
        }
    }
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::reading::NOT_READ;
    use hub_core::vocab::HUMAN;

    fn ladder() -> Ladder {
        let p = |name: &str, fail: u32, error: Option<&str>, state: &'static str| Project {
            project: name.into(),
            profile: "bnb".into(),
            stage: "dev".into(),
            next: hub_core::display::Shown::next("alpha"),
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
                requirement: Shown::note("Store page signed off, with every listing field, screenshot, rating and price filled in"),
                check: Shown::note_kept("human"),
                check_kind: HUMAN.into(),
                ..Default::default()
            }],
            gate_says: Shown::note("report only until 2026-11-19 (in 6 days)"),
            gate_level: Level::Warn,
            filer_says: Shown::note("last 04:30 today: 2 filed"),
            kinds_says: Shown::note("on fix feat; off legal"),
            failing: 2,
            ..Default::default()
        }
    }

    fn text(l: &[Line]) -> Vec<String> {
        l.iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn the_ladder_draws_its_tiles_then_both_tables_then_coverage_at_80_columns() {
        let p = Palette::default();
        let cov = crate::coveragetab::tests::coverage();
        let (l, at) = page(Some(&ladder()), Some(&cov), &ProjView::default(), p, 80);
        let t = text(&l);
        assert!(t.iter().all(|s| crate::fit::len(s) <= 80), "{t:#?}");
        assert!(
            t.iter()
                .any(|s| s.starts_with("GATE warn report only until 2026-11-19")),
            "{t:#?}"
        );
        assert!(t.iter().any(|s| s.starts_with("Read from: stages.md")));
        let head = t
            .iter()
            .position(|s| s.starts_with("PROJECTS BY STAGE (2)"))
            .expect("the projects head");
        assert_eq!(l[head].spans[0].style, p.head());
        assert!(
            t[head + 1].contains("Enter its Stage page"),
            "the projects table has the keys first: {}",
            t[head + 1]
        );
        let busy = t.iter().find(|s| s.starts_with("busy")).expect("busy row");
        assert!(busy.contains("2  2 todo"), "{busy}");
        let odd = t.iter().find(|s| s.starts_with("odd")).expect("odd row");
        assert!(
            odd.contains(NOT_READ),
            "a check that could not run says so: {odd}"
        );
        assert!(t.iter().any(|s| s.starts_with("REQUIREMENTS (1)")));
        assert!(t
            .iter()
            .any(|s| s.contains("Store page signed off") && s.contains("human")));
        assert!(t.iter().any(|s| s.starts_with("COVERAGE (")), "{t:#?}");
        assert!(
            t.iter().any(|s| s.contains("Not read: kb_project_number")),
            "coverage says which store it could not read"
        );
        let red = l
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.trim() == "red")
            .expect("garden's red legal cell");
        assert_eq!(red.style, p.bad());
        let at = at.expect("the projects table has the cursor first");
        assert!(
            t[at].starts_with("busy"),
            "the cursor is on the first project: {}",
            t[at]
        );
    }

    #[test]
    fn coverage_with_the_keys_has_the_cursor_and_nothing_read_says_reading() {
        let p = Palette::default();
        let cov = crate::coveragetab::tests::coverage();
        // The cursor moves under Coverage's head, past the Ladder's lines.
        let pv = ProjView {
            cfocus: true,
            ..Default::default()
        };
        let (l, at) = page(Some(&ladder()), Some(&cov), &pv, p, 80);
        let t = text(&l);
        let cov_head = t.iter().position(|s| s.starts_with("COVERAGE (")).unwrap();
        assert!(at.expect("coverage's cursor") > cov_head, "{t:#?}");
        // NEGATIVE CONTROL: before either read, each part says it is reading and nothing is picked.
        let (l, at) = page(None, None, &ProjView::default(), p, 80);
        assert_eq!(
            text(&l),
            [READING_LADDER, "", READING_COVERAGE, ""].map(String::from)
        );
        assert!(at.is_none());
    }

    #[test]
    fn t_moves_the_keys_and_enter_opens_the_projects_stage_page() {
        let mut pv = ProjView {
            lfocus: true,
            ..Default::default()
        };
        let mut tv = TaskView::default();
        let l = ladder();
        let cards = [hub_core::projects::Card {
            profile: "bnb".into(),
            project: "busy".into(),
            ..Default::default()
        }];
        assert!(pv.lkey(&mut tv, KeyEvent::from(KeyCode::Char('t')), &cards, &l, 10));
        assert!(pv.lreqs);
        assert!(
            !pv.lkey(&mut tv, KeyEvent::from(KeyCode::Enter), &cards, &l, 10),
            "Enter on a requirement opens nothing"
        );
        // From Requirements `t` hands the keys to Coverage, whose `t` (`ckey`) hands them back.
        assert!(pv.lkey(&mut tv, KeyEvent::from(KeyCode::Char('t')), &cards, &l, 10));
        assert!(
            pv.cfocus && !pv.lreqs,
            "Requirements hands the keys to Coverage"
        );
        pv.cfocus = false;
        assert!(pv.lkey(&mut tv, KeyEvent::from(KeyCode::Enter), &cards, &l, 10));
        assert!(!pv.lfocus, "Enter leaves the Ladder for the project");
        assert_eq!(tv.project, Some(("bnb".into(), "busy".into())));
        assert_eq!(pv.inner, "stage");
    }
}
