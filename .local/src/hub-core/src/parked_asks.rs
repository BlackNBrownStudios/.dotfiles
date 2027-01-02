//! Home's Parked asks (`agent-ask list --parked`) on the shared table (docs/dashboards.md rule 7):
//! the asks the human parked until a date, soonest back first. The reader is `boards::ask_list`;
//! this file only says what the table's columns are, so both surfaces filter and sort one way.

use crate::boards::Ask;
use crate::table::{Row, Val};

/// The Parked table: one row per parked ask. There is one state, so no chip but `all`; `back` is
/// the revisit date (UTC, text that sorts as time), and `ask` its id, which `ask:=<id>` names.
impl Row for Ask {
    const COLUMNS: &'static [&'static str] = &["project", "back", "question", "ask"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["project"];
    const KEY: &'static [&'static str] = &["project", "question"];
    const LEAD: &'static str = "question";
    const GLANCE: &'static [&'static str] = &["back"];

    fn val(&self, col: &str) -> Val {
        match col {
            "project" => Val::word(&self.project),
            "back" => Val::word(&self.parked_until),
            "question" => Val::word(if self.title.is_empty() {
                self.question.full()
            } else {
                self.title.full()
            }),
            "ask" => Val::word(&self.id),
            _ => Val::None,
        }
    }

    fn in_state(&self, _state: &str) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Shown;
    use crate::table::View;

    fn ask(id: &str, project: &str, until: &str, title: &str) -> Ask {
        Ask {
            id: id.into(),
            project: project.into(),
            parked_until: until.into(),
            title: Shown::title(title),
            question: Shown::note(&format!("{title}? the long form")),
            ..Ask::default()
        }
    }

    fn rows() -> Vec<Ask> {
        vec![
            ask("a1", "dotfiles", "2026-12-09", "Keep the old runner"),
            ask("b2", "playground", "2026-12-03", "Pick a gate budget"),
            ask("c3", "dotfiles", "2026-12-20", "Rename the lane"),
        ]
    }

    fn ids(v: &View, rows: &[Ask]) -> Vec<String> {
        v.summary(rows).0.iter().map(|a| a.id.clone()).collect()
    }

    #[test]
    fn a_bare_word_finds_an_ask_by_its_question() {
        let v = View::new::<Ask>("gate", "", "", "");
        assert_eq!(ids(&v, &rows()), ["b2"]);
    }

    #[test]
    fn a_project_term_keeps_only_that_projects_asks() {
        let v = View::new::<Ask>("project:dotfiles", "", "", "");
        assert_eq!(ids(&v, &rows()), ["a1", "c3"]);
        let (_, t) = v.summary(&rows());
        assert_eq!((t.shown, t.total), (2, 3));
        assert_eq!(t.facets.len(), 1, "the project facet is offered");
    }

    #[test]
    fn back_sorts_by_the_revisit_date_and_an_id_term_names_one_ask() {
        let v = View::new::<Ask>("", "", "back", "asc");
        assert_eq!(ids(&v, &rows()), ["b2", "a1", "c3"]);
        let v = View::new::<Ask>("ask:=c3", "", "", "");
        assert_eq!(ids(&v, &rows()), ["c3"]);
    }
}
