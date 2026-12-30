//! The two link panels on the Flow tab, drawn under the rail while their link is picked ([`PANELS`]).
//! Intake (agent-web's `#flow/gates`): the hours and the gates, both described once in
//! `hub_core::flow::gates` and drawn here and in agent-web: per hour what came in, was admitted,
//! refused, started and finished, then the intake and queue settings and each board's switches. Every line's trace under them (`#flow/intake`) is agent-web's alone.
//! Dispatch (`#flow/controls`): the keys of the registry groups dispatch reads (`DISPATCH_GROUPS`), then each
//! project with dispatch off, core or backfill, or a focus. Read-only here: agent-web's Flow sets them, or
//! `settings` and `notes projects`.

use hub_core::flow::gates;
use hub_core::intake_trace::{self, Hour};
use hub_core::settings_page::{Page, ProjectRow, ProjectsGroup};
use hub_core::settings_rows::{setting_rows, SettingRow};
use hub_core::settings_view;
use hub_core::view::Part;
use ratatui::text::Line;

use crate::fit::{cell, clip_line, wrap, Table};
use crate::fmt::Palette;
use crate::pagedraw::Draw;

/// Each Flow section a panel holds as (section, the rail link it draws under), as
/// `hub_core::layout`'s flow sections and agent-web's `queue.js` name them: the intake link's
/// gates and the trace under them, and the dispatch link's controls.
pub const PANELS: [(&str, &str); 3] = [
    ("gates", "intake"),
    ("intake", "intake"),
    ("controls", "dispatch"),
];

/// The link a Flow section word opens a panel under, if it is one.
pub fn link_of(section: &str) -> Option<&'static str> {
    PANELS
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case(section))
        .map(|(_, l)| *l)
}

/// The link key itself when it has a panel.
pub fn panel(link: &str) -> Option<&'static str> {
    PANELS.iter().find(|(_, l)| *l == link).map(|(_, l)| *l)
}

/// One read of a panel: the settings registry, and for intake the intake record's hours.
pub struct Gates {
    pub page: Page,
    pub hours: Vec<Hour>,
    pub errors: Vec<hub_core::display::Shown>,
}

/// The read `link`'s panel draws: dispatch's is the registry alone.
pub fn read(runner: &dyn hub_core::session_actions::Runner, link: &str, now: i64) -> Gates {
    let page = hub_core::settings_page::read(runner);
    if link != "intake" {
        return Gates {
            page,
            hours: vec![],
            errors: vec![],
        };
    }
    let g = intake_trace::read(runner, intake_trace::DAYS_DEFAULT);
    Gates {
        page,
        hours: intake_trace::hours(&g.lines, now, intake_trace::HOURS),
        errors: g.errors,
    }
}

/// `link`'s panel; `Reading` until the first read.
pub fn lines(link: &str, g: Option<&Gates>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let dispatch = link == "dispatch";
    let Some(g) = g else {
        let what = if dispatch {
            "dispatch controls"
        } else {
            "intake gates"
        };
        return vec![Line::styled(format!("Reading the {what}..."), p.dim())];
    };
    if dispatch {
        return controls(&g.page, p, w);
    }
    intake(g, p, w)
}

/// Intake's panel: hub-core's hours and gates, the shared description agent-web draws too, with the
/// registry groups spliced in where its `settings-group` control stands.
fn intake(g: &Gates, p: Palette, w: usize) -> Vec<Line<'static>> {
    // The terminal lists the boards that need a look: agent-web's table has the search and the paging.
    let all = &g.page.projects.rows;
    let rows: Vec<&ProjectRow> = all
        .iter()
        .filter(|r| r.intake == "paused" || r.inbox == "off")
        .collect();
    let sections = [
        gates::hours(&g.hours, &g.errors),
        gates::gates(&rows, all.len(), g.page.projects.error.as_ref(), None),
    ];
    let draw = Draw::plain(p, w);
    let mut out = vec![];
    for mut s in sections {
        let parts = std::mem::take(&mut s.parts);
        draw.section(&s, &mut out);
        // a section with no parts closes with a blank line; the parts bring their own
        out.pop();
        for part in &parts {
            match part {
                Part::Ctl(c) if c.ctl == gates::REGISTRY => {
                    out.extend(registry(
                        &g.page,
                        &c.target,
                        "No intake or queue group",
                        p,
                        w,
                    ));
                }
                _ => out.extend(draw.parts_lines(std::slice::from_ref(part))),
            }
        }
        out.push(Line::raw(""));
    }
    out.extend(hint("Only paused or off boards are listed here, and every line's trace is on agent-web, Flow, intake. Set a board's intake and inbox in agent-web's Flow, intake, or with `settings` and `notes projects`.", p, w));
    out
}

/// The keys of the registry groups the `inner` panel draws, on Settings' key table, or why there
/// are none.
fn registry(page: &Page, inner: &str, none: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let rows = setting_rows(&page.groups, inner);
    let why = match &page.error {
        Some(why) => why.full().to_string(),
        None if rows.is_empty() => format!("{none} in the settings registry."),
        None => {
            let kept: Vec<&SettingRow> = rows.iter().collect();
            let mut out = Draw::plain(p, w).parts_lines(&settings_view::keys(&kept, None));
            out.push(Line::raw(""));
            return out;
        }
    };
    vec![failed(&why, p, w), Line::raw("")]
}

/// Where a part is changed or drawn instead: dim, wrapped to `w` so a narrow terminal keeps it all.
fn hint(text: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    wrap(&words, " ", w.max(20))
        .into_iter()
        .map(|l| clip_line(Line::styled(l, p.dim()), w))
        .collect()
}

fn heading(text: String, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(text, p.dim()), w)
}

fn failed(why: &str, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(why.to_string(), p.bad()), w)
}

/// Dispatch's panel: the registry groups dispatch reads, then the projects with a switch set.
fn controls(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = registry(page, "dispatch", "No dispatch group", p, w);
    out.extend(dispatch_projects(&page.projects, p, w));
    out
}

/// One row per project with dispatch off, core or backfill, or a focus, so a quiet fleet is a short table;
/// the count says how many projects there are.
fn dispatch_projects(g: &ProjectsGroup, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &g.error {
        return vec![failed(&format!("Projects: {}", why.full()), p, w)];
    }
    let set = |r: &&ProjectRow| &*r.dispatch != "on" || r.prio == "focus";
    let rows: Vec<_> = g.rows.iter().filter(set).collect();
    let mut out = vec![heading(
        format!(
            "PROJECTS  {} projects, {} with a switch set",
            g.rows.len(),
            rows.len()
        ),
        p,
        w,
    )];
    out.extend(
        Table {
            header: vec!["PROJECT", "DISPATCH", "FOCUS"],
            rows: rows
                .iter()
                .map(|r| {
                    vec![
                        cell(r.label(), p.head()),
                        r.dispatch.to_string().into(),
                        if r.prio == "focus" {
                            format!("until {}", r.focus_until).into()
                        } else {
                            "-".into()
                        },
                    ]
                })
                .collect(),
            keep: vec![0, 1, 2],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out.extend(hint(
        "Set these in agent-web's Flow, dispatch, or with `settings` and `notes projects`. The fleet switch is the dispatch hold on the rail.",
        p,
        w,
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_page::{Group, Item, ProjectRow, ProjectsGroup};

    fn board(profile: &str, name: &str, intake: &'static str) -> ProjectRow {
        ProjectRow {
            profile: profile.into(),
            project: name.into(),
            intake: intake.into(),
            inbox: "on".into(),
            dispatch: "on".into(),
            ..ProjectRow::default()
        }
    }

    fn page() -> Page {
        Page {
            groups: vec![
                Group {
                    id: "pace".into(),
                    title: Shown::name("Pace"),
                    items: vec![Item {
                        key: "pace.RESERVE_PCT".into(),
                        ..Item::default()
                    }],
                    ..Group::default()
                },
                Group {
                    id: "dispatch".into(),
                    title: Shown::name("Dispatch"),
                    inner: "dispatch".into(),
                    items: vec![Item {
                        key: "dispatch.FILL_MAX".into(),
                        value_str: "4".into(),
                        ..Item::default()
                    }],
                },
                Group {
                    id: "queue".into(),
                    title: Shown::name("Queue"),
                    inner: "intake".into(),
                    items: vec![Item {
                        key: "queue.HANDOFF_KEEP_D".into(),
                        value_str: "14".into(),
                        ..Item::default()
                    }],
                },
            ],
            projects: ProjectsGroup {
                rows: vec![
                    board("bnb", "shape-city", "paused"),
                    ProjectRow {
                        inbox: "off".into(),
                        ..board("bnb", "demo", "open")
                    },
                    board("home", "quiet", "open"),
                    ProjectRow {
                        dispatch: "off".into(),
                        prio: "focus".into(),
                        focus_until: "12-01 14:30".into(),
                        ..board("home", "finance", "open")
                    },
                ],
                ..ProjectsGroup::default()
            },
            ..Page::default()
        }
    }

    fn gates(page: Page) -> Gates {
        Gates {
            page,
            hours: vec![
                Hour {
                    at: 7200,
                    came_in: 4,
                    admitted: 2,
                    refused: 1,
                    started: 1,
                    done: 0,
                },
                Hour {
                    at: 3600,
                    came_in: 1,
                    done: 2,
                    ..Hour::default()
                },
            ],
            errors: vec![],
        }
    }

    fn text(l: &[Line<'static>]) -> String {
        l.iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_panel_shows_the_hours_then_the_window_and_each_paused_or_off_board() {
        let s = text(&lines(
            "intake",
            Some(&gates(page())),
            Palette::default(),
            120,
        ));
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        assert!(s.contains("LAST 2 HOURS (5 in, 2 done)"), "{s}");
        assert!(
            s.contains("came in") && s.contains("refused") && s.contains("done"),
            "{s}"
        );
        assert!(
            !s.contains("admitted,"),
            "today's counts are the link's: {s}"
        );
        let row = s
            .lines()
            .find(|l| l.contains("queue.HANDOFF_KEEP_D"))
            .unwrap();
        assert!(row.contains("Queue") && row.contains("14"), "{s}");
        assert!(
            !s.contains("pace.RESERVE_PCT"),
            "Fleet's group is Settings': {s}"
        );
        assert!(
            !s.contains("dispatch.FILL_MAX"),
            "dispatch's group is its own panel's: {s}"
        );
        assert!(s.contains("GATES (4 boards)"), "{s}");
        assert!(
            s.contains("bnb/shape-city") && s.contains("bnb/demo"),
            "{s}"
        );
        // the control: a board with nothing paused or off is no row
        assert!(!s.contains("home/quiet"), "{s}");
        assert!(s.contains("paused") && s.contains("off"), "{s}");
        assert!(!s.contains("No intake or queue group"), "{s}");
    }

    #[test]
    fn a_failed_read_says_why_and_still_draws_the_rest() {
        assert!(text(&lines("intake", None, Palette::default(), 80))
            .contains("Reading the intake gates"));
        let mut pg = page();
        pg.groups.retain(|g| g.inner != "intake");
        let mut g = gates(pg);
        g.errors
            .push(hub_core::display::Shown::note("notes log: boom"));
        let s = text(&lines("intake", Some(&g), Palette::default(), 120));
        assert!(
            s.contains("notes log: boom") && s.contains("LAST 2 HOURS"),
            "{s}"
        );
        assert!(
            s.contains("No intake or queue group in the settings registry"),
            "{s}"
        );
        let g = gates(Page {
            error: Some(Shown::note("settings: boom")),
            ..page()
        });
        let s = text(&lines("intake", Some(&g), Palette::default(), 120));
        assert!(
            s.contains("settings: boom") && s.contains("bnb/demo"),
            "{s}"
        );
    }

    #[test]
    fn each_section_word_opens_its_links_panel() {
        assert_eq!(link_of("gates"), Some("intake"));
        assert_eq!(
            link_of("intake"),
            Some("intake"),
            "the trace drawn under the intake panel"
        );
        assert_eq!(link_of("controls"), Some("dispatch"));
        assert_eq!(panel("dispatch"), Some("dispatch"));
        // the control: a link or a word with no panel opens none
        assert_eq!(panel("running"), None);
        assert_eq!(link_of("inbox"), None);
    }

    #[test]
    fn dispatchs_panel_shows_its_groups_then_each_project_with_a_switch_set() {
        let mut g = gates(page());
        g.hours.clear();
        let s = text(&lines("dispatch", Some(&g), Palette::default(), 120));
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        let row = s.lines().find(|l| l.contains("dispatch.FILL_MAX")).unwrap();
        assert!(row.contains("Dispatch") && row.contains('4'), "{s}");
        assert!(s.contains("4 projects, 1 with a switch set"), "{s}");
        assert!(
            s.contains("home/finance") && !s.contains("SHARE") && s.contains("until 12-01 14:30"),
            "{s}"
        );
        // the control: intake's parts and Fleet's group are not drawn here
        assert!(
            !s.contains("LAST ") && !s.contains("queue.HANDOFF_KEEP_D"),
            "{s}"
        );
        assert!(
            !s.contains("pace.RESERVE_PCT") && !s.contains("bnb/shape-city"),
            "{s}"
        );
        assert!(text(&lines("dispatch", None, Palette::default(), 80))
            .contains("Reading the dispatch controls"));
        let mut pg = page();
        pg.groups.retain(|g| g.inner != "dispatch");
        let s = text(&lines(
            "dispatch",
            Some(&gates(pg)),
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("No dispatch group in the settings registry") && s.contains("home/finance"),
            "{s}"
        );
    }
}
