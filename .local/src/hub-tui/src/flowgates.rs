//! The intake link's panel on the Flow tab (agent-web's `#flow/gates`), drawn under the rail while
//! intake is picked: per hour what came in, what the gate admitted and refused, and what was started
//! and finished (`hub_core::intake_trace::hours`), then the gates on new agent rows: today's counts,
//! the daily cap and the admission window (`hub_core::settings_page`'s intake groups) and each board
//! paused, off or counted today. Read-only here: agent-web's Flow, intake sets them, or `settings`
//! and `notes projects`.

use hub_core::intake_trace::{self, Hour};
use hub_core::settings_page::{IntakeGroup, Page, ProjectRow};
use ratatui::text::{Line, Span};

use crate::fit::{cell, clip_line, Table};
use crate::fmt::Palette;
use crate::settingstab::{failed, groups, heading, hint};

/// The link key the panel draws under.
pub const LINK: &str = "intake";

/// One read of the panel: the settings registry and the intake record's hours.
pub struct Gates {
    pub page: Page,
    pub hours: Vec<Hour>,
    pub errors: Vec<String>,
}

pub fn read(runner: &dyn hub_core::session_actions::Runner, now: i64) -> Gates {
    let g = intake_trace::read(runner, intake_trace::DAYS_DEFAULT);
    Gates {
        page: hub_core::settings_page::read(runner),
        hours: intake_trace::hours(&g.lines, now, intake_trace::HOURS),
        errors: g.errors,
    }
}

/// The panel: the hours, then the gates; `Reading` until the first read.
pub fn lines(g: Option<&Gates>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let Some(g) = g else {
        return vec![Line::styled("Reading the intake gates...", p.dim())];
    };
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
    out.extend(g.errors.iter().map(|e| failed(e, p, w)));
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
        "Each line counts once per column, in the hour it first did that; every line is on the Log tab, intake.",
        p,
        w,
    ));
    out.push(Line::raw(""));
    out
}

/// Today's counts, the daily cap and the admission window, then the boards.
fn gates(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![today(&page.intake, p, w), Line::raw("")];
    match &page.error {
        Some(why) => {
            out.push(failed(why, p, w));
            out.push(Line::raw(""));
        }
        None => match groups(page, true, p, w) {
            g if g.is_empty() => {
                out.push(failed(
                    "No intake or queue group in the settings registry.",
                    p,
                    w,
                ));
                out.push(Line::raw(""));
            }
            g => out.extend(g),
        },
    }
    out.extend(projects(page, p, w));
    out
}

/// One row per project with its intake paused, its inbox off or a row admitted or refused today.
fn projects(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &page.projects.error {
        return vec![failed(&format!("Projects: {why}"), p, w)];
    }
    let all = &page.projects.rows;
    let count = |r: &ProjectRow| {
        page.intake
            .rows
            .iter()
            .find(|d| d.project == r.name)
            .map_or((0, 0), |d| (d.admitted, d.refused))
    };
    let set = |r: &&ProjectRow| r.intake == "paused" || r.inbox == "off" || count(r) != (0, 0);
    let rows: Vec<_> = all.iter().filter(set).collect();
    let mut out = vec![heading(
        format!(
            "PROJECTS  {} projects, {} paused, off or counted today",
            all.len(),
            rows.len()
        ),
        p,
        w,
    )];
    out.extend(
        Table {
            header: vec!["PROJECT", "INTAKE", "INBOX", "ADMITTED", "REFUSED"],
            rows: rows
                .iter()
                .map(|r| {
                    let (a, n) = count(r);
                    vec![
                        cell(r.label(), p.head()),
                        r.intake.to_string().into(),
                        r.inbox.to_string().into(),
                        a.to_string().into(),
                        cell(n.to_string(), if n > 0 { p.warn() } else { p.dim() }),
                    ]
                })
                .collect(),
            keep: vec![0, 1, 2, 3, 4],
            right: vec![3, 4],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out.extend(hint("Set the cap, the window and a project's intake and inbox in agent-web's Flow, intake, or with `settings` and `notes projects`.", p, w));
    out
}

/// Today's intake counts, or why they could not be read.
fn today(ik: &IntakeGroup, p: Palette, w: usize) -> Line<'static> {
    match &ik.error {
        Some(why) => failed(&format!("today's counts: {why}"), p, w),
        None => clip_line(
            Line::from(vec![
                Span::raw(format!("today ({}): {} admitted, ", ik.date, ik.admitted)),
                Span::styled(
                    format!("{} refused", ik.refused),
                    if ik.refused > 0 {
                        p.warn()
                    } else {
                        ratatui::style::Style::new()
                    },
                ),
            ]),
            w,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_page::{Group, IntakeDay, Item, ProjectsGroup};

    fn board(profile: &str, name: &str, intake: &'static str) -> ProjectRow {
        ProjectRow {
            profile: profile.into(),
            name: name.into(),
            intake,
            inbox: "on",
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
                    id: "queue".into(),
                    title: Shown::name("Queue"),
                    inner: "intake",
                    items: vec![Item {
                        key: "queue.AQ_HELD_DAYS".into(),
                        value_text: "7".into(),
                        ..Item::default()
                    }],
                },
            ],
            intake: IntakeGroup {
                date: "2026-12-01".into(),
                admitted: 3,
                refused: 2,
                rows: vec![IntakeDay {
                    project: "demo".into(),
                    admitted: 3,
                    refused: 2,
                }],
                ..IntakeGroup::default()
            },
            projects: ProjectsGroup {
                rows: vec![
                    board("bnb", "shape-city", "paused"),
                    board("bnb", "demo", "open"),
                    board("home", "quiet", "open"),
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
    fn the_panel_shows_the_hours_then_the_caps_the_counts_and_each_paused_or_counted_board() {
        let s = text(&lines(Some(&gates(page())), Palette::default(), 120));
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        assert!(s.contains("LAST 2 HOURS  5 in, 2 done"), "{s}");
        assert!(
            s.contains("CAME IN") && s.contains("REFUSED") && s.contains("DONE"),
            "{s}"
        );
        assert!(
            s.contains("today (2026-12-01): 3 admitted, 2 refused"),
            "{s}"
        );
        assert!(
            s.contains("QUEUE  1 settings") && s.contains("queue.AQ_HELD_DAYS"),
            "{s}"
        );
        assert!(!s.contains("PACE"), "Fleet's group is Settings': {s}");
        assert!(
            s.contains("3 projects, 2 paused, off or counted today"),
            "{s}"
        );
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
        assert!(text(&lines(None, Palette::default(), 80)).contains("Reading"));
        let mut pg = page();
        pg.groups.retain(|g| g.inner != "intake");
        let mut g = gates(pg);
        g.errors.push("notes log: boom".into());
        let s = text(&lines(Some(&g), Palette::default(), 120));
        assert!(
            s.contains("notes log: boom") && s.contains("LAST 2 HOURS"),
            "{s}"
        );
        assert!(
            s.contains("No intake or queue group in the settings registry"),
            "{s}"
        );
        let g = gates(Page {
            error: Some("settings: boom".into()),
            ..page()
        });
        let s = text(&lines(Some(&g), Palette::default(), 120));
        assert!(
            s.contains("settings: boom") && s.contains("bnb/demo"),
            "{s}"
        );
    }
}
