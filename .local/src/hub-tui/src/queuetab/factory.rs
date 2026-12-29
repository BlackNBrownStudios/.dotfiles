//! The Flow tab's FACTORY lines under INBOX: the factory definition each project runs on
//! (`hub_core::factory`, agent-web's Factory inner tab). The hub's Flow has no inner tabs, so it
//! draws the short form, always shown: a line per definition with its hash (what items are stamped
//! with at start and `fleet-bench models --by factory` splits by), its stages in flow order and
//! its gate count, then what a project's file changes from the base. The full stage and gate tables
//! are the web tab's and `kblab factory show`'s.

use hub_core::factory::{Definition, Factories};
use ratatui::text::{Line, Span};

use crate::fit::clip_line;
use crate::fmt::{heading, Palette};

/// The lines: the heading, then the read's faults, then a line per definition and one per change.
pub(super) fn lines(f: Option<&Factories>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let n = f.map_or(String::new(), |f| format!(" ({})", f.rows.len()));
    let mut out = vec![clip_line(
        heading(
            &format!("FACTORY{n}"),
            "  each definition and its hash, which items carry as factory:",
            p,
        ),
        w,
    )];
    let Some(f) = f else {
        out.push(Line::styled("reading", p.dim()));
        return out;
    };
    for e in &f.faults {
        out.push(clip_line(Line::styled(e.clone(), p.warn()), w));
    }
    let name_w = f.rows.iter().map(|d| who(d).len()).max().unwrap_or(0);
    for d in &f.rows {
        let flow: Vec<&str> = d.stages.iter().map(|s| s.stage.as_str()).collect();
        out.push(clip_line(
            Line::from(vec![
                Span::raw(format!("  {:<name_w$}  ", who(d))),
                Span::styled(d.hash.clone(), p.head()),
                Span::raw(format!(
                    "  {}  {} gates  ",
                    flow.join(" -> "),
                    d.gates.len()
                )),
                Span::styled(d.file.clone(), p.dim()),
            ]),
            w,
        ));
        for c in &d.changes {
            out.push(clip_line(
                Line::styled(
                    format!(
                        "  {:<name_w$}  {} {} -> {}",
                        "", c.path, c.base, c.value
                    ),
                    p.dim(),
                ),
                w,
            ));
        }
    }
    out
}

/// The base reads as every project with no file of its own.
fn who(d: &Definition) -> &str {
    d.project.as_deref().unwrap_or("base")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::factory::{Change, StageRow};

    fn def(project: Option<&str>, hash: &str, changes: Vec<Change>) -> Definition {
        let stage = |s: &str| StageRow {
            stage: s.into(),
            worker: String::new(),
            outputs: vec![],
            routes: vec![],
            max_runs: None,
        };
        Definition {
            project: project.map(String::from),
            file: project.map_or("factory.json".into(), |p| format!("projects/{p}.json")),
            hash: hash.into(),
            changes,
            stages: vec![stage("build"), stage("land")],
            gates: vec![],
        }
    }

    #[test]
    fn each_definition_is_a_line_with_its_hash_and_flow_and_a_project_its_changes_under_it() {
        let f = Factories {
            rows: vec![
                def(None, "aaaaaaaaaaaa", vec![]),
                def(
                    Some("game"),
                    "bbbbbbbbbbbb",
                    vec![Change {
                        path: "stages.build.max_runs".into(),
                        base: "5".into(),
                        value: "3".into(),
                    }],
                ),
            ],
            faults: vec!["projects/odd.json: not JSON".into()],
        };
        let t: Vec<String> = lines(Some(&f), Palette { no_color: true }, 200)
            .iter()
            .map(plain)
            .collect();
        assert!(t[0].starts_with("FACTORY (2)"), "{t:?}");
        assert_eq!(t[1], "projects/odd.json: not JSON");
        assert_eq!(
            t[2],
            "  base  aaaaaaaaaaaa  build -> land  0 gates  factory.json"
        );
        assert!(t[3].starts_with("  game  bbbbbbbbbbbb"), "{t:?}");
        assert_eq!(t[4], "        stages.build.max_runs 5 -> 3");
        let none: Vec<String> = lines(None, Palette { no_color: true }, 200)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(none[1], "reading");
    }
}
