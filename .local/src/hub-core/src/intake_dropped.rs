//! Dropped intake lines, read from the synced stores through their CLI verbs.

use crate::display::{Notes, Shown};
use crate::intake::{json, run};
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The `from` of a dropped capture line; like the outbox's, it has no owner. The page's Restore
/// runs `<from>-restore` for it.
const CAPTURES: &str = "captures";

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    pub from: String,
    pub profile: String,
    pub owner: Option<String>,
    #[serde(rename = "raw")]
    pub raw_line: String,
    pub text: Shown,
    pub why: Shown,
    pub day: Option<String>,
    pub by: String,
}

impl Row for Line {
    const COLUMNS: &'static [&'static str] =
        &["text", "from", "profile", "owner", "day", "why", "by"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["from", "profile", "owner", "by"];
    const KEY: &'static [&'static str] = &["from", "text", "profile", "day"];
    const LEAD: &'static str = "text";
    const GLANCE: &'static [&'static str] = &["from", "day", "why"];

    fn val(&self, col: &str) -> Val {
        Val::word(match col {
            "text" => self.text.full(),
            "from" => &self.from,
            "profile" => &self.profile,
            "owner" => self.owner.as_deref().unwrap_or(""),
            "day" => self.day.as_deref().unwrap_or(""),
            "why" => self.why.full(),
            "by" => &self.by,
            _ => "",
        })
    }

    fn in_state(&self, _: &str) -> bool {
        false
    }
}

#[derive(Clone, Debug, Default)]
pub struct Gathered {
    pub rows: Vec<Line>,
    pub errors: Vec<Shown>,
}

#[derive(Deserialize)]
struct Entry {
    raw: String,
    text: String,
    why: String,
    day: Option<String>,
    by: String,
}

#[derive(Deserialize)]
struct Board {
    projects: Vec<Project>,
}

#[derive(Deserialize)]
struct Project {
    profile: String,
    project: String,
}

fn append(
    g: &mut Gathered,
    runner: &dyn Runner,
    argv: &[&str],
    from: &str,
    profile: &str,
    owner: Option<&str>,
) {
    match run(runner, argv).and_then(|s| json::<Vec<Entry>>(argv, &s)) {
        Ok(entries) => g.rows.extend(entries.into_iter().map(|e| Line {
            from: from.into(),
            profile: profile.into(),
            owner: owner.map(str::to_string),
            raw_line: e.raw,
            text: Shown::note(&e.text),
            why: Shown::note(&e.why),
            day: e.day,
            by: e.by,
        })),
        Err(e) => g.errors.note(format!("{}: {e}", argv.join(" "))),
    }
}

pub fn read(runner: &dyn Runner) -> Gathered {
    let mut g = Gathered::default();
    // The stores with no project: the outbox, and the dated captures behind `notes inbox`.
    for (noun, from) in [("outbox", "outbox"), ("inbox", CAPTURES)] {
        append(
            &mut g,
            runner,
            &["notes", noun, "dropped", "--json"],
            from,
            "",
            None,
        );
    }
    let argv = &["notes", "board", "--json"];
    match run(runner, argv).and_then(|s| json::<Board>(argv, &s)) {
        Ok(board) => {
            let projects: BTreeSet<_> = board
                .projects
                .into_iter()
                .map(|p| (p.profile, p.project))
                .collect();
            for (profile, project) in projects {
                append(
                    &mut g,
                    runner,
                    &[
                        "notes",
                        "--profile",
                        &profile,
                        "ptask",
                        &project,
                        "inbox",
                        "dropped",
                        "--json",
                    ],
                    &project,
                    &profile,
                    Some("human"),
                );
            }
        }
        Err(e) => g.errors.note(format!("{}: {e}", argv.join(" "))),
    }
    g.rows.sort_by(|a, b| b.day.cmp(&a.day));
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fake {
        calls: RefCell<Vec<Vec<String>>>,
        broken: bool,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.to_vec());
            if argv[1] == "board" {
                return Ok(r#"{"projects":[{"profile":"home","project":"empty"},{"profile":"work","project":"empty"}]}"#.into());
            }
            if self.broken && argv[1] == "outbox" {
                return Err("store unavailable".into());
            }
            Ok(r#"[{"raw":"- idea <!-- dropped: stale 2026-12-20 by human -->","text":"idea","why":"stale","day":"2026-12-20","by":"human"}]"#.into())
        }
    }

    #[test]
    fn reads_each_project_once_even_without_waiting_lines() {
        let f = Fake {
            calls: Default::default(),
            broken: false,
        };
        let got = read(&f);
        assert!(got.errors.is_empty());
        assert_eq!(got.rows.len(), 4);
        assert_eq!(f.calls.borrow().len(), 5);
        assert!(f.calls.borrow().contains(
            &["notes", "inbox", "dropped", "--json"]
                .map(String::from)
                .to_vec()
        ));
        assert!(got
            .rows
            .iter()
            .any(|r| r.from == "captures" && r.owner.is_none() && r.profile.is_empty()));
        assert!(got
            .rows
            .iter()
            .any(|r| r.profile == "work" && r.owner.as_deref() == Some("human")));
        assert!(got.rows[0].raw_line.contains("dropped:"));
        let view = crate::table::View::new::<Line>("profile:work owner:human", "", "day", "desc");
        let (rows, _) = view.summary(&got.rows);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn failed_store_is_visible_and_other_stores_remain() {
        let f = Fake {
            calls: Default::default(),
            broken: true,
        };
        let got = read(&f);
        assert_eq!(got.rows.len(), 3);
        assert_eq!(got.errors.len(), 1);
        assert!(got.errors[0]
            .full()
            .contains("outbox dropped --json: store unavailable"));
    }
}
