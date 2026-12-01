//! The Settings tab: every operator-tunable value the fleet reads at run time
//! (`hub_core::settings_page`, the one read agent-web draws too), the value in force, where it came
//! from and its default, one table per group, then the Projects group: each project's switches
//! (intake, inbox, dispatch, share). Read-only here: a value is set, ended and its history read in
//! agent-web's Settings or with the `settings` CLI (the one writer); a project's intake key stays
//! on the Projects tab (`I`), its other switches are set in agent-web or with `notes projects`.
//! Below the registry, the live switches (`hub_core::settings_live`): the fleet pause, the machine
//! mode, the holds and the Sentinel watches, each read here and changed in agent-web or by its own CLI.

use hub_core::layout::{self, Tab};
use hub_core::settings_live::Live;
use hub_core::settings_page::{Item, Page, ProjectRow, ProjectsGroup};
use ratatui::text::{Line, Span};

use crate::fit::{cell, clip_line, wrap, Table};
use crate::fmt::Palette;
use crate::innertabs;

/// One read of the tab: the registry and the live switches.
pub struct Read {
    pub page: Page,
    pub live: Live,
}

pub fn read(runner: &dyn hub_core::session_actions::Runner) -> Read {
    Read {
        page: hub_core::settings_page::read(runner),
        live: hub_core::settings_live::read(runner),
    }
}

/// `--once --tab settings`: the page as plain lines; the exit code is the registry read's.
pub fn print(p: Palette, w: usize, out: &mut impl std::io::Write) -> i32 {
    let r = read(&hub_core::session_actions::System);
    for l in lines(Some(&r), "", p, w) {
        let _ = writeln!(out, "{}", crate::fit::plain(&l));
    }
    i32::from(r.page.error.is_some())
}

pub fn tab() -> &'static Tab {
    layout::resolve("settings").expect("hub_core::layout has a settings tab")
}

/// The tally line above the tables: what is set off its default, and what needs the operator.
fn tally(page: &Page, p: Palette, w: usize) -> Line<'static> {
    let t = &page.tally;
    let mut spans = vec![Span::raw(format!(
        "{} settings, {} off default, {} windows",
        t.total, t.overridden, t.windows
    ))];
    if !t.next_end_text.is_empty() {
        spans.push(Span::raw(format!(", next ends {}", t.next_end_text)));
    }
    if t.stale > 0 {
        spans.push(Span::styled(format!(", {} stale", t.stale), p.warn()));
    }
    if t.unreadable > 0 {
        spans.push(Span::styled(
            format!(", {} unreadable", t.unreadable),
            p.bad(),
        ));
    }
    clip_line(Line::from(spans), w)
}

fn row(i: &Item, p: Palette) -> Vec<crate::fit::Cell> {
    let level = match i.level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => ratatui::style::Style::new(),
    };
    let source = if i.overridden {
        ratatui::style::Style::new()
    } else {
        p.dim()
    };
    vec![
        cell(i.key.clone(), p.head()),
        cell(i.value_text.clone(), level),
        cell(i.source_text.clone(), source),
        i.default_text.clone().into(),
        cell(i.range.clone(), p.dim()),
    ]
}

/// The Projects group: one row per project with a switch off its default, so a quiet fleet is a
/// short table; the count says how many projects there are.
fn projects(g: &ProjectsGroup, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &g.error {
        return vec![clip_line(
            Line::styled(format!("Projects: {why}"), p.bad()),
            w,
        )];
    }
    let set = |r: &&ProjectRow| {
        r.intake == "paused"
            || r.inbox == "off"
            || r.dispatch == "off"
            || r.share.is_some()
            || r.prio == "focus"
    };
    let rows: Vec<_> = g.rows.iter().filter(set).collect();
    let mut out = vec![clip_line(
        Line::styled(
            format!(
                "PROJECTS  {} projects, {} with a switch set",
                g.rows.len(),
                rows.len()
            ),
            p.dim(),
        ),
        w,
    )];
    out.extend(
        Table {
            header: vec!["PROJECT", "INTAKE", "INBOX", "DISPATCH", "SHARE", "FOCUS"],
            rows: rows
                .iter()
                .map(|r| {
                    vec![
                        cell(format!("{}/{}", r.profile, r.name), p.head()),
                        r.intake.to_string().into(),
                        r.inbox.to_string().into(),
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
            keep: vec![0, 1, 2, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out
}

/// The body: the strip, the tally, then each group's heading, table and the notes of the settings
/// that carry one (a stale override, an unreadable value).
pub fn lines(read: Option<&Read>, on: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![innertabs::strip(tab(), on, &[], p, w)];
    let Some(read) = read else {
        out.push(Line::styled("Reading the settings...", p.dim()));
        return out;
    };
    // The switches have their own errors, so a registry that cannot be read does not hide them.
    out.extend(registry(&read.page, p, w));
    out.push(Line::raw(""));
    out.extend(switches(&read.live, p, w));
    out
}

fn registry(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if let Some(why) = &page.error {
        out.push(clip_line(Line::styled(why.clone(), p.bad()), w));
        return out;
    }
    out.push(tally(page, p, w));
    out.push(Line::raw(""));
    for g in &page.groups {
        out.push(clip_line(
            Line::styled(
                format!(
                    "{}  {} settings",
                    g.title.text().to_uppercase(),
                    g.items.len()
                ),
                p.dim(),
            ),
            w,
        ));
        out.extend(
            Table {
                header: vec!["KEY", "VALUE", "SOURCE", "DEFAULT", "RANGE"],
                rows: g.items.iter().map(|i| row(i, p)).collect(),
                keep: vec![0, 1, 2, 3, 4],
                right: vec![1, 3],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
        for i in g.items.iter().filter(|i| !i.note.is_empty()) {
            let style = if i.level == "bad" { p.bad() } else { p.warn() };
            for l in wrap(&[format!("{}: {}", i.key, i.note.full())], " ", w) {
                out.push(clip_line(Line::styled(l, style), w));
            }
        }
        out.push(Line::raw(""));
    }
    out.extend(projects(&page.projects, p, w));
    out.push(clip_line(
        Line::styled(
            "Set or end a value in agent-web's Settings, or with `settings set` and `settings end`.",
            p.dim(),
        ),
        w,
    ));
    out
}

fn heading(text: String, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(text, p.dim()), w)
}

fn hue(level: &str, p: Palette) -> ratatui::style::Style {
    match level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => ratatui::style::Style::new(),
    }
}

fn failed(why: &str, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(why.to_string(), p.bad()), w)
}

/// The fleet pause: since when and why, or running.
fn pause_lines(l: &Live, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    if let Some(e) = &l.pause.error {
        out.push(failed(e, p, w));
    } else if l.pause.paused {
        let why = l.pause.reason.text();
        out.push(clip_line(
            Line::styled(
                format!(
                    "paused since {}{}: no runner starts a session",
                    l.pause.since,
                    if why.is_empty() {
                        String::new()
                    } else {
                        format!(" ({why})")
                    }
                ),
                hue(l.pause.level, p),
            ),
            w,
        ));
    } else {
        out.push(clip_line(Line::raw("running"), w));
    }
}

/// The machine mode, and what the clock wants when it was set by hand.
fn mode_lines(l: &Live, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    if let Some(e) = &l.mode.error {
        out.push(failed(e, p, w));
    } else {
        let m = &l.mode;
        let by = if m.by == "hand" {
            "set by hand"
        } else {
            "by the clock"
        };
        out.push(clip_line(
            Line::styled(
                format!("{} ({}), {by}", m.mode, m.level),
                if m.off_clock {
                    p.warn()
                } else {
                    ratatui::style::Style::new()
                },
            ),
            w,
        ));
        if m.off_clock {
            out.push(clip_line(
                Line::styled(
                    format!(
                        "the clock wants {} in the {} ({}); auto gives it back",
                        m.clock_mode, m.part, m.window
                    ),
                    p.dim(),
                ),
                w,
            ));
        }
        if !m.dispatch_held_by.is_empty() {
            out.push(clip_line(
                Line::styled(
                    format!("dispatch is held by {}", m.dispatch_held_by),
                    p.warn(),
                ),
                w,
            ));
        }
    }
}

/// The holds: one row each, or none held.
fn holds_lines(l: &Live, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    if let Some(e) = &l.holds.error {
        out.push(failed(e, p, w));
    } else if l.holds.rows.is_empty() {
        out.push(clip_line(Line::raw("none held"), w));
    } else {
        out.extend(
            Table {
                header: vec!["RESOURCE", "KIND", "BY", "SINCE", "UNTIL", "REASON"],
                rows: l
                    .holds
                    .rows
                    .iter()
                    .map(|h| {
                        vec![
                            cell(h.resource.clone(), p.head()),
                            h.kind.clone().into(),
                            h.by.clone().into(),
                            h.since.clone().into(),
                            h.until.clone().into(),
                            cell(h.reason.text().to_string(), hue(h.level, p)),
                        ]
                    })
                    .collect(),
                keep: vec![0, 1, 2, 3, 4, 5],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
    }
}

/// The watches: state and whether each is paused.
fn watches_lines(l: &Live, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    let ws = &l.watches;
    if let Some(e) = &ws.error {
        out.push(failed(e, p, w));
    } else {
        out.extend(
            Table {
                header: vec![
                    "WATCH",
                    "STATE",
                    "SEVERITY",
                    "SYSTEM",
                    "PAUSED",
                    "QUARANTINE",
                ],
                rows: ws
                    .rows
                    .iter()
                    .map(|r| {
                        vec![
                            cell(r.name.clone(), p.head()),
                            cell(r.state.clone(), p.hue(r.level)),
                            r.severity.clone().into(),
                            cell(r.system.clone(), p.dim()),
                            if r.paused {
                                cell("paused", p.warn())
                            } else {
                                "".into()
                            },
                            match &r.quarantine {
                                Some(q) => cell(
                                    format!("until {} ({}): {}", q.until, q.owner, q.why.text()),
                                    p.warn(),
                                ),
                                None => "".into(),
                            },
                        ]
                    })
                    .collect(),
                keep: vec![0, 1, 2, 3, 4, 5],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
    }
}

/// The live switches: the pause, the machine mode, the holds and the watches. Read-only here.
fn switches(l: &Live, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![heading("FLEET PAUSE".into(), p, w)];
    pause_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading("MACHINE MODE".into(), p, w));
    mode_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading(format!("HOLDS  {}", l.holds.rows.len()), p, w));
    holds_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    let ws = &l.watches;
    out.push(heading(
        format!(
            "WATCHES  {} tripped, {} paused, {} quarantined",
            ws.tripped, ws.paused, ws.quarantined
        ),
        p,
        w,
    ));
    watches_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(clip_line(
        Line::styled(
            "Change these in agent-web's Settings, or with agent-hold, agentctl pause, machine-mode and watch-companion-loop pause and quarantine.",
            p.dim(),
        ),
        w,
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_page::{Group, Tally};

    fn item(key: &str, value: &str, overridden: bool, note: &str, level: &'static str) -> Item {
        Item {
            key: key.into(),
            value_text: value.into(),
            source_text: if overridden { "override" } else { "default" }.into(),
            default_text: "200".into(),
            range: "0 to 1000".into(),
            overridden,
            note: Shown::note(note),
            level,
            ..Item::default()
        }
    }

    fn page() -> Page {
        Page {
            error: None,
            tally: Tally {
                total: 2,
                overridden: 1,
                windows: 0,
                stale: 1,
                ..Tally::default()
            },
            groups: vec![Group {
                id: "pace".into(),
                title: Shown::name("Pace"),
                items: vec![
                    item(
                        "pace.BURN_OVER_PCT",
                        "400",
                        true,
                        "a standing override is a second default: settings promote pace.BURN_OVER_PCT makes it the default, settings end pace.BURN_OVER_PCT drops it",
                        "warn",
                    ),
                    item("pace.RESERVE_PCT", "10", false, "", "ok"),
                ],
            }],
            projects: ProjectsGroup {
                error: None,
                rows: vec![
                    ProjectRow {
                        profile: "bnb".into(),
                        name: "shape-city".into(),
                        intake: "paused",
                        inbox: "on",
                        dispatch: "off",
                        share: Some(30),
                        prio: "focus",
                        focus_until: "12-01 14:30".into(),
                        ..ProjectRow::default()
                    },
                    ProjectRow {
                        profile: "bnb".into(),
                        name: "demo".into(),
                        intake: "open",
                        inbox: "on",
                        dispatch: "on",
                        ..ProjectRow::default()
                    },
                ],
                ..ProjectsGroup::default()
            },
            ..Page::default()
        }
    }

    fn read_of(page: Page) -> Read {
        Read {
            page,
            live: Live::default(),
        }
    }

    fn text(l: &[Line<'static>]) -> String {
        l.iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_tab_shows_each_group_its_tally_and_a_stale_override_note() {
        let s = text(&lines(Some(&read_of(page())), "", Palette::default(), 100));
        assert!(s.lines().all(|l| l.chars().count() <= 100), "{s}");
        assert!(
            s.contains("2 settings, 1 off default, 0 windows, 1 stale"),
            "{s}"
        );
        assert!(s.contains("PACE  2 settings"), "{s}");
        assert!(
            s.contains("pace.RESERVE_PCT") && s.contains("0 to 1000"),
            "{s}"
        );
        assert!(s.contains("settings promote pace.BURN_OVER_PCT"), "{s}");
        // the control: a setting with no note adds no note line
        assert_eq!(s.matches("pace.RESERVE_PCT").count(), 1, "{s}");
        // Projects: only a project with a switch set is a row; the count says how many there are.
        assert!(s.contains("2 projects, 1 with a switch set"), "{s}");
        assert!(s.contains("bnb/shape-city") && s.contains("30%"), "{s}");
        assert!(!s.contains("bnb/demo"), "{s}");
    }

    #[test]
    fn an_unread_registry_says_so_and_a_failed_read_says_why() {
        let s = text(&lines(None, "", Palette::default(), 80));
        assert!(s.contains("Reading the settings"), "{s}");
        let bad = Page {
            error: Some("settings: boom".into()),
            ..Page::default()
        };
        let s = text(&lines(Some(&read_of(bad)), "", Palette::default(), 80));
        assert!(
            s.contains("settings: boom") && !s.contains("0 settings"),
            "{s}"
        );
    }
    fn live() -> Live {
        use hub_core::settings_live::{HoldRow, Holds, Mode, Pause, Quarantine, WatchRow, Watches};
        Live {
            holds: Holds {
                rows: vec![HoldRow {
                    resource: "dispatch".into(),
                    kind: "resource".into(),
                    by: "human".into(),
                    since: "Mon 30 Nov 08:00".into(),
                    until: "Mon 30 Nov 12:00".into(),
                    reason: Shown::note("deploy window"),
                    can_release: true,
                    level: "ok",
                }],
                ..Holds::default()
            },
            pause: Pause {
                paused: true,
                since: "Mon 30 Nov 07:00".into(),
                reason: Shown::note("rebooting"),
                level: "warn",
                ..Pause::default()
            },
            mode: Mode {
                mode: "quiet".into(),
                level: "low".into(),
                by: "hand".into(),
                part: "day".into(),
                window: "08:00-22:00".into(),
                clock_mode: "full".into(),
                off_clock: true,
                ..Mode::default()
            },
            watches: Watches {
                rows: vec![WatchRow {
                    name: "disk-full".into(),
                    state: "TRIP".into(),
                    severity: "high".into(),
                    paused: true,
                    quarantine: Some(Quarantine {
                        until: "Tue 1 Dec 14:30".into(),
                        owner: "human".into(),
                        why: Shown::note("waits on the vendor"),
                    }),
                    ..WatchRow::default()
                }],
                tripped: 1,
                paused: 1,
                quarantined: 1,
                ..Watches::default()
            },
        }
    }

    #[test]
    fn the_switches_show_the_pause_the_mode_the_holds_and_the_watches() {
        let r = Read {
            page: page(),
            live: live(),
        };
        let s = text(&lines(Some(&r), "", Palette::default(), 120));
        assert!(
            s.contains("paused since Mon 30 Nov 07:00 (rebooting)"),
            "{s}"
        );
        assert!(s.contains("quiet (low), set by hand"), "{s}");
        assert!(s.contains("the clock wants full"), "{s}");
        assert!(s.contains("HOLDS  1") && s.contains("deploy window"), "{s}");
        assert!(
            s.contains("WATCHES  1 tripped, 1 paused, 1 quarantined") && s.contains("disk-full"),
            "{s}"
        );
        assert!(s.contains("waits on the vendor"), "{s}");
        assert!(s.contains("until 12-01 14:30"), "{s}");
        // Negative control: a fleet that runs, with nothing held, says so.
        let r = Read {
            page: page(),
            live: Live::default(),
        };
        let s = text(&lines(Some(&r), "", Palette::default(), 120));
        assert!(s.contains("running") && s.contains("none held"), "{s}");
    }

    #[test]
    fn a_registry_that_cannot_be_read_does_not_hide_the_switches() {
        let r = Read {
            page: Page {
                error: Some("settings: boom".into()),
                ..Page::default()
            },
            live: live(),
        };
        let s = text(&lines(Some(&r), "", Palette::default(), 120));
        assert!(
            s.contains("settings: boom") && s.contains("FLEET PAUSE"),
            "{s}"
        );
    }
}
