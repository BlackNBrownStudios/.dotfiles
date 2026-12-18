//! The two link panels on the Flow tab, drawn under the rail while their link is picked ([`PANELS`]).
//! Intake (agent-web's `#flow/gates`): per hour what came in, what the gate admitted and refused, and
//! what was started and finished (`hub_core::intake_trace::hours`), then the gates on new agent rows:
//! the intake and queue settings (`hub_core::settings_page`'s intake groups) and each board paused
//! or off. Every line's trace under them (`#flow/intake`) is agent-web's alone.
//! Dispatch (`#flow/controls`): the registry groups dispatch reads (`DISPATCH_GROUPS`), then each
//! project with dispatch off, core or backfill, a share or a focus. Read-only here: agent-web's Flow sets them, or
//! `settings` and `notes projects`.

use hub_core::intake_trace::{self, Hour};
use hub_core::settings_page::{Page, ProjectRow, ProjectsGroup};
use ratatui::text::Line;

use crate::fit::{cell, Table};
use crate::fmt::Palette;
use crate::settingstab::{failed, groups, heading, hint};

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
    let mut out = hours(g, p, w);
    out.extend(gates(&g.page, p, w));
    out
}

/// Newest hour first; the heading sums the hours shown.
fn hours(g: &Gates, p: Palette, w: usize) -> Vec<Line<'static>> {
    let sum = |f: fn(&Hour) -> usize| g.hours.iter().map(f).sum::<usize>();
    let mut out = vec![heading(
        format!(
            "LAST {} HOURS  {} in, {} done",
            g.hours.len(),
            sum(|h| h.came_in),
            sum(|h| h.done)
        ),
        p,
        w,
    )];
    out.extend(g.errors.iter().map(|e| failed(e.text(), p, w)));
    let n = |v: usize, warn: bool| {
        cell(
            v.to_string(),
            match (v, warn) {
                (0, _) => p.dim(),
                (_, true) => p.warn(),
                _ => ratatui::style::Style::new(),
            },
        )
    };
    out.extend(
        Table {
            header: vec!["HOUR", "CAME IN", "ADMITTED", "REFUSED", "STARTED", "DONE"],
            rows: g
                .hours
                .iter()
                .map(|h| {
                    let at = chrono::DateTime::from_timestamp(h.at, 0)
                        .unwrap_or_default()
                        .with_timezone(&chrono::Local);
                    vec![
                        cell(at.format("%H:%M").to_string(), p.head()),
                        n(h.came_in, false),
                        n(h.admitted, false),
                        n(h.refused, true),
                        n(h.started, false),
                        n(h.done, false),
                    ]
                })
                .collect(),
            keep: vec![0, 1, 2, 3, 4, 5],
            right: vec![1, 2, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.extend(hint(
        "Each line counts once per column, in the hour it first did that; every line's trace is on agent-web, Flow, intake.",
        p,
        w,
    ));
    out.push(Line::raw(""));
    out
}

/// The intake and queue settings, then the boards.
fn gates(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = registry(page, "intake", "No intake or queue group", p, w);
    out.extend(projects(page, p, w));
    out
}

/// The registry groups drawn on the `inner` panel, or why there are none.
fn registry(page: &Page, inner: &str, none: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let why = match &page.error {
        Some(why) => why.full().to_string(),
        None => match groups(page, inner, p, w) {
            g if !g.is_empty() => return g,
            _ => format!("{none} in the settings registry."),
        },
    };
    vec![failed(&why, p, w), Line::raw("")]
}

/// One row per project with its intake paused or its inbox off.
fn projects(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &page.projects.error {
        return vec![failed(&format!("Projects: {}", why.full()), p, w)];
    }
    let all = &page.projects.rows;
    let rows: Vec<_> = all
        .iter()
        .filter(|r| r.intake == "paused" || r.inbox == "off")
        .collect();
    let mut out = vec![heading(
        format!(
            "PROJECTS  {} projects, {} paused or off",
            all.len(),
            rows.len()
        ),
        p,
        w,
    )];
    out.extend(
        Table {
            header: vec!["PROJECT", "INTAKE", "INBOX"],
            rows: rows
                .iter()
                .map(|r| {
                    vec![
                        cell(r.label(), p.head()),
                        r.intake.to_string().into(),
                        r.inbox.to_string().into(),
                    ]
                })
                .collect(),
            keep: vec![0, 1, 2],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out.extend(hint("Set the admission window and a project's intake and inbox in agent-web's Flow, intake, or with `settings` and `notes projects`. Today's admitted and refused rows are the intake link's lines above.", p, w));
    out
}

/// Dispatch's panel: the registry groups dispatch reads, then the projects with a switch set.
fn controls(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = registry(page, "dispatch", "No dispatch group", p, w);
    out.extend(dispatch_projects(&page.projects, p, w));
    out
}

/// One row per project with dispatch off, core or backfill, a share or a focus, so a quiet fleet is a short table;
/// the count says how many projects there are.
fn dispatch_projects(g: &ProjectsGroup, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &g.error {
        return vec![failed(&format!("Projects: {}", why.full()), p, w)];
    }
    let set = |r: &&ProjectRow| &*r.dispatch != "on" || r.share.is_some() || r.prio == "focus";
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
            header: vec!["PROJECT", "DISPATCH", "SHARE", "FOCUS"],
            rows: rows
                .iter()
                .map(|r| {
                    vec![
                        cell(r.label(), p.head()),
                        r.dispatch.to_string().into(),
                        r.share.map_or("-".into(), |n| format!("{n}%")).into(),
                        if r.prio == "focus" {
                            format!("until {}", r.focus_until).into()
                        } else {
                            "-".into()
                        },
                    ]
                })
                .collect(),
            keep: vec![0, 1, 2, 3],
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
                        key: "queue.AQ_HELD_DAYS".into(),
                        value_str: "7".into(),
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
                        share: Some(30),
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
        assert!(s.contains("LAST 2 HOURS  5 in, 2 done"), "{s}");
        assert!(
            s.contains("CAME IN") && s.contains("REFUSED") && s.contains("DONE"),
            "{s}"
        );
        assert!(
            !s.contains("admitted,"),
            "today's counts are the link's: {s}"
        );
        assert!(
            s.contains("QUEUE  1 settings") && s.contains("queue.AQ_HELD_DAYS"),
            "{s}"
        );
        assert!(!s.contains("PACE"), "Fleet's group is Settings': {s}");
        assert!(
            !s.contains("dispatch.FILL_MAX"),
            "dispatch's group is its own panel's: {s}"
        );
        assert!(s.contains("4 projects, 2 paused or off"), "{s}");
        assert!(
            s.contains("bnb/shape-city") && s.contains("bnb/demo"),
            "{s}"
        );
        // the control: a project with nothing set and nothing counted is no row
        assert!(!s.contains("home/quiet"), "{s}");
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
        assert!(
            s.contains("DISPATCH  1 settings") && s.contains("dispatch.FILL_MAX"),
            "{s}"
        );
        assert!(s.contains("4 projects, 1 with a switch set"), "{s}");
        assert!(
            s.contains("home/finance") && s.contains("30%") && s.contains("until 12-01 14:30"),
            "{s}"
        );
        // the control: intake's parts and Fleet's group are not drawn here
        assert!(
            !s.contains("LAST ") && !s.contains("queue.AQ_HELD_DAYS"),
            "{s}"
        );
        assert!(!s.contains("PACE") && !s.contains("bnb/shape-city"), "{s}");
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
