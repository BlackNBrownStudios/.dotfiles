//! The two link panels on the Flow tab, drawn under the rail while their link is picked ([`PANELS`]).
//! Intake (agent-web's `#flow/gates`): the hours and the gates, both described once in
//! `hub_core::flow::gates` and drawn here and in agent-web: per hour what came in, was admitted,
//! refused, started and finished, then the intake and queue settings and each board's switches. Every line's trace under them (`#flow/intake`) is agent-web's alone.
//! Dispatch (`#flow/controls`): Dispatch now and the controls, both described once in
//! `hub_core::flow::controls`: the last pass, its limits, the queue's counts and the projects left
//! waiting, then the registry groups dispatch reads (`DISPATCH_GROUPS`) and each project with
//! dispatch off or a focus. Read-only here: agent-web's Flow sets them, or `settings` and
//! `notes projects`.

use hub_core::dispatch_now::{self, projects_source, queue_source};
use hub_core::flow::{controls, gates};
use hub_core::intake_trace::{self, Hour};
use hub_core::pass_health::Pass;
use hub_core::queue::Queue;
use hub_core::settings_page::{Page, ProjectRow};
use hub_core::settings_rows::{setting_rows, SettingRow};
use hub_core::settings_view;
use hub_core::view::{Part, Section};
use ratatui::text::Line;
use serde_json::Value;

use crate::fit::{clip_line, wrap};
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

/// Dispatch now's own reads: the last pass and the limits it judged. The counts are the queue
/// the tab already holds, the projects the settings page.
pub struct Now {
    pub pass: Result<Option<Pass>, String>,
    pub headroom: Result<Value, String>,
}

/// One read of a panel: the settings registry, for intake the intake record's hours, for dispatch
/// Dispatch now's reads.
pub struct Gates {
    pub page: Page,
    pub hours: Vec<Hour>,
    pub errors: Vec<hub_core::display::Shown>,
    pub now: Option<Now>,
}

/// The read `link`'s panel draws.
pub fn read(runner: &dyn hub_core::session_actions::Runner, link: &str, now: i64) -> Gates {
    let page = hub_core::settings_page::read(runner);
    if link != "intake" {
        let path = hub_core::capacity::headroom_path();
        return Gates {
            page,
            hours: vec![],
            errors: vec![],
            now: Some(Now {
                pass: dispatch_now::read_pass(now),
                headroom: hub_core::capacity::headroom(&path)
                    .map_err(|e| format!("headroom.json: {e}")),
            }),
        };
    }
    let g = intake_trace::read(runner, intake_trace::DAYS_DEFAULT);
    Gates {
        page,
        hours: intake_trace::hours(&g.lines, now, intake_trace::HOURS),
        errors: g.errors,
        now: None,
    }
}

/// `link`'s panel; `Reading` until the first read. `q` is the queue the tab holds (Dispatch now's
/// counts), None before its first read.
pub fn lines(
    link: &str,
    g: Option<&Gates>,
    q: Option<&Queue>,
    at: i64,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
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
        return dispatch_panel(g, q, at, p, w);
    }
    intake(g, p, w)
}

/// Intake's panel: hub-core's hours and gates, the shared description agent-web draws too.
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
    let mut out = spliced(sections, &g.page, p, w);
    out.extend(hint("Only paused or off boards are listed here, and every line's trace is on agent-web, Flow, intake. Set a board's intake and inbox in agent-web's Flow, intake, or with `settings` and `notes projects`.", p, w));
    out
}

/// Dispatch's panel: hub-core's Dispatch now and controls, the shared description agent-web draws too.
fn dispatch_panel(
    g: &Gates,
    q: Option<&Queue>,
    at: i64,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let not_read = |what: &str| format!("{what}: not read yet");
    let (pass, headroom) = match &g.now {
        Some(n) => (n.pass.clone(), n.headroom.as_ref().map_err(Clone::clone)),
        None => (Err(not_read("last pass")), Err(not_read("headroom.json"))),
    };
    let queue = q.map_or_else(|| Err(not_read("queue")), queue_source);
    let d = dispatch_now::build(pass, headroom, queue, projects_source(&g.page));
    // The terminal lists the projects off their defaults: agent-web's table has the search and the paging.
    let all = &g.page.projects.rows;
    let rows: Vec<&ProjectRow> = all
        .iter()
        .filter(|r| &*r.dispatch != "on" || r.prio == "focus")
        .collect();
    let error = g.page.error.as_ref().or(g.page.projects.error.as_ref());
    let sections = [
        controls::now(&d, at),
        controls::controls(&rows, all.len(), error, None, &g.page.projects.focus_hours),
    ];
    let mut out = spliced(sections, &g.page, p, w);
    out.extend(hint("Only projects with dispatch off or a focus are listed here. Set them in agent-web's Flow, dispatch, or with `settings` and `notes projects`. The fleet switch is the dispatch hold on the rail.", p, w));
    out
}

/// Each section drawn as `pagedraw` draws it, with the registry groups spliced in where its
/// `settings-group` control stands.
fn spliced<const N: usize>(
    sections: [Section; N],
    page: &Page,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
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
                    out.extend(registry(page, &c.target, p, w));
                }
                _ => out.extend(draw.parts_lines(std::slice::from_ref(part))),
            }
        }
        out.push(Line::raw(""));
    }
    out
}

/// The keys of the registry groups the `inner` panel draws, on Settings' key table, or why there
/// are none.
fn registry(page: &Page, inner: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let rows = setting_rows(&page.groups, inner);
    let why = match &page.error {
        Some(why) => why.full().to_string(),
        None if rows.is_empty() && inner == "intake" => {
            "No intake or queue group in the settings registry.".into()
        }
        None if rows.is_empty() => format!("No {inner} group in the settings registry."),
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

fn failed(why: &str, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(why.to_string(), p.bad()), w)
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
            now: None,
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
            None,
            0,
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
        assert!(
            text(&lines("intake", None, None, 0, Palette::default(), 80))
                .contains("Reading the intake gates")
        );
        let mut pg = page();
        pg.groups.retain(|g| g.inner != "intake");
        let mut g = gates(pg);
        g.errors
            .push(hub_core::display::Shown::note("notes log: boom"));
        let s = text(&lines("intake", Some(&g), None, 0, Palette::default(), 120));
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
        let s = text(&lines("intake", Some(&g), None, 0, Palette::default(), 120));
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

    fn dispatch(page: Page, pass: Result<Option<Pass>, String>) -> Gates {
        Gates {
            now: Some(Now {
                pass,
                headroom: Ok(serde_json::json!({
                    "held": "load 5.1 over the 4.0 cap",
                    "held_kind": "load",
                })),
            }),
            hours: vec![],
            ..gates(page)
        }
    }

    #[test]
    fn dispatchs_panel_shows_dispatch_now_then_its_groups_then_each_project_off_its_default() {
        let q = Queue::default();
        let g = dispatch(page(), Ok(None));
        let s = text(&lines(
            "dispatch",
            Some(&g),
            Some(&q),
            0,
            Palette::default(),
            120,
        ));
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        assert!(s.contains("DISPATCH NOW"), "{s}");
        assert!(
            s.contains("No dispatch pass is recorded in the dispatch store."),
            "{s}"
        );
        assert!(s.contains("Held: load 5.1 over the 4.0 cap"), "{s}");
        let waiting = s.split_once("NOT TAKEN NOW").map_or("", |(_, w)| w);
        assert!(
            waiting
                .lines()
                .take(3)
                .any(|l| l.contains("home/finance") && l.contains("off")),
            "finance is off: {s}"
        );
        let row = s.lines().find(|l| l.contains("dispatch.FILL_MAX")).unwrap();
        assert!(row.contains("Dispatch") && row.contains('4'), "{s}");
        assert!(s.contains("CONTROLS (4 projects)"), "{s}");
        assert!(
            s.contains("home/finance") && s.contains("until 12-01 14:30"),
            "{s}"
        );
        // the control: intake's parts, Fleet's group and projects on their defaults are not drawn here
        assert!(
            !s.contains("LAST ") && !s.contains("queue.HANDOFF_KEEP_D"),
            "{s}"
        );
        assert!(
            !s.contains("pace.RESERVE_PCT") && !s.contains("bnb/shape-city"),
            "{s}"
        );
    }

    #[test]
    fn dispatchs_panel_says_each_unread_source_and_draws_the_rest() {
        assert!(
            text(&lines("dispatch", None, None, 0, Palette::default(), 80))
                .contains("Reading the dispatch controls")
        );
        let mut pg = page();
        pg.groups.retain(|g| g.inner != "dispatch");
        let g = dispatch(pg, Err("last pass: unreadable".into()));
        let s = text(&lines(
            "dispatch",
            Some(&g),
            None,
            0,
            Palette::default(),
            120,
        ));
        assert!(s.contains("last pass: unreadable"), "{s}");
        assert!(s.contains("queue: not read yet"), "{s}");
        assert!(
            s.contains("No dispatch group in the settings registry") && s.contains("home/finance"),
            "{s}"
        );
        // NEGATIVE CONTROL: with every project on its defaults the table says how many there are.
        let mut pg = page();
        pg.projects
            .rows
            .retain(|r| r.dispatch == "on" && r.prio != "focus");
        let g = dispatch(pg, Ok(None));
        let s = text(&lines(
            "dispatch",
            Some(&g),
            Some(&Queue::default()),
            0,
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("None of the 3 projects has dispatch off or a focus."),
            "{s}"
        );
    }
}
