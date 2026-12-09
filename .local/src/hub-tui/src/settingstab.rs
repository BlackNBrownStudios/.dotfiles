//! The Settings tab: every operator-tunable value the fleet reads at run time
//! (`hub_core::settings_page`, the one read agent-web draws too) and the live switches
//! (`hub_core::settings_live`), under the same four inner tabs as agent-web's Settings
//! (`hub_core::layout`), one shown at a time and stepped with Left and Right. Fleet: the tally and
//! the registry's sections (`settings_page::SECTIONS`, one per system) but the KPI bars, which
//! Bars draws, and intake's and dispatch's, which the Flow tab's link panels draw (`flowgates`,
//! with each project's switches).
//! Switches: the machine mode and the holds (the `runners` hold stops the runners); each stage's switch is on the Flow tab, which this names. Watches: the Sentinel watches.
//! Read-only here: a value is set, ended and its history read in agent-web's Settings or with the
//! `settings` CLI (the one writer); a switch is changed in agent-web or by its own CLI.

use hub_core::layout::{self, Tab};
use hub_core::settings_live::Live;
use hub_core::settings_page::{Group, Item, Page, RunnerRow};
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

/// `--once --tab settings [part]`: the inner tab a word names (Fleet without one) as plain lines;
/// the exit code is 1 when that part's read failed.
pub fn print(section: Option<&str>, p: Palette, w: usize, out: &mut impl std::io::Write) -> i32 {
    let on = shown(section.unwrap_or_default());
    let r = read(&hub_core::session_actions::System);
    for l in lines(Some(&r), on, p, w) {
        let _ = writeln!(out, "{}", crate::fit::plain(&l));
    }
    i32::from(failed_read(&r, on))
}

/// Whether the read the inner tab `on` draws failed.
fn failed_read(r: &Read, on: &str) -> bool {
    let l = &r.live;
    match on {
        "switches" => l.mode.error.is_some() || l.holds.error.is_some(),
        "watches" => l.watches.error.is_some(),
        _ => r.page.error.is_some(),
    }
}

pub fn tab() -> &'static Tab {
    layout::resolve("settings").expect("hub_core::layout has a settings tab")
}

/// The inner tab a word opens: an inner id or a section id; anything else is the first, Fleet.
pub fn shown(word: &str) -> &'static str {
    layout::inner_tab(tab(), Some(word)).map_or("", |i| i.id)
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
    let level = match &*i.level {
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

/// The body: the strip, then only the open inner tab (`on`; an unknown one is Fleet).
pub fn lines(read: Option<&Read>, on: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let on = shown(on);
    let mut out = vec![innertabs::strip(tab(), on, &[], p, w)];
    let Some(read) = read else {
        out.push(Line::styled("Reading the settings...", p.dim()));
        return out;
    };
    out.extend(match on {
        "switches" => switches(&read.live, p, w),
        "watches" => watches(&read.live, p, w),
        "bars" => bars(&read.page, p, w),
        _ => registry(&read.page, p, w),
    });
    out
}

/// Fleet: the tally, then each registry group Fleet draws.
fn registry(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &page.error {
        return vec![failed(why, p, w)];
    }
    let mut out = vec![tally(page, p, w), Line::raw("")];
    out.extend(groups(page, "fleet", p, w));
    out.extend(hint(
        "Set or end a value in agent-web's Settings, or with `settings set` and `settings end`.",
        p,
        w,
    ));
    out
}

/// Bars: the scorecard's bars, the registry's KPI section, set as Fleet's rows are.
fn bars(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &page.error {
        return vec![failed(why, p, w)];
    }
    let mut out = groups(page, "bars", p, w);
    out.extend(hint(
        "Only the human moves a bar: in agent-web's Settings, or with `settings set`.",
        p,
        w,
    ));
    out
}

/// The registry groups the `inner` panel draws (`fleet`, or Flow's `intake` or `dispatch`), by
/// `Group::inner` (`settings_page::inner_of`), as agent-web splits them: each one's heading, table
/// and the notes of the settings that carry one (a stale override, an unreadable value).
pub(crate) fn groups(page: &Page, inner: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for g in page.groups.iter().filter(|g| g.inner == inner) {
        out.extend(group(g, p, w));
    }
    out
}

fn group(g: &Group, p: Palette, w: usize) -> Vec<Line<'static>> {
    if !g.runners.is_empty() {
        return runners(g, p, w);
    }
    let mut out = vec![heading(
        format!(
            "{}  {} settings",
            g.title.text().to_uppercase(),
            g.items.len()
        ),
        p,
        w,
    )];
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
    out.extend(notes(&g.items, p, w));
    out.push(Line::raw(""));
    out
}

/// The Runners section as agent-web draws it (`settings_page::runners_of`): one row per runner, its
/// switch, call budget, how many of its keys are off default and how many it has; under the table
/// each changed key with its source, so no change is hidden, and the notes of any that carry one.
fn runners(g: &Group, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![heading(
        format!(
            "{}  {} runners",
            g.title.text().to_uppercase(),
            g.runners.len()
        ),
        p,
        w,
    )];
    out.extend(
        Table {
            header: vec!["RUNNER", "ON", "CALL BUDGET", "CHANGED", "KEYS"],
            rows: g.runners.iter().map(|r| runner_row(g, r, p)).collect(),
            keep: vec![0, 1, 2, 3, 4],
            right: vec![2, 4],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    // every changed key gets a line with its source, the switch and budget too, so a window that
    // turned a runner off reads apart from a standing override
    for i in g.items.iter().filter(|i| i.overridden) {
        out.push(clip_line(
            Line::raw(format!("{} = {} ({})", i.key, i.value_text, i.source_text)),
            w,
        ));
    }
    out.extend(notes(&g.items, p, w));
    out.extend(hint(
        "A runner's other keys: open its row in agent-web's Settings, or run `settings`.",
        p,
        w,
    ));
    out.push(Line::raw(""));
    out
}

/// One runner's row: its id, its switch as the value cell draws it, its call budget, how many of
/// its keys are changed and how many it has.
fn runner_row(g: &Group, r: &RunnerRow, p: Palette) -> Vec<crate::fit::Cell> {
    let of = |k: &Option<String>| {
        k.as_ref()
            .and_then(|k| g.items.iter().find(|i| &i.key == k))
    };
    let its: Vec<&Item> = g.items.iter().filter(|i| r.keys.contains(&i.key)).collect();
    let changed = its.iter().filter(|i| i.overridden).count();
    vec![
        cell(r.id.clone(), p.head()),
        of(&r.on).map_or_else(|| cell("-", p.dim()), |i| row(i, p).swap_remove(1)),
        of(&r.budget).map_or_else(|| cell("-", p.dim()), |i| row(i, p).swap_remove(1)),
        if changed > 0 {
            format!("{changed} changed").into()
        } else {
            cell("default", p.dim())
        },
        cell(its.len().to_string(), p.dim()),
    ]
}

/// The note under each setting that carries one (a stale override, an unreadable value).
fn notes(items: &[Item], p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for i in items.iter().filter(|i| !i.note.is_empty()) {
        let style = if i.level == "bad" { p.bad() } else { p.warn() };
        for l in wrap(&[format!("{}: {}", i.key, i.note.full())], " ", w) {
            out.push(clip_line(Line::styled(l, style), w));
        }
    }
    out
}

/// Where a part is changed or drawn instead: dim, wrapped to `w` so a narrow terminal keeps it all.
pub(crate) fn hint(text: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    wrap(&words, " ", w.max(20))
        .into_iter()
        .map(|l| clip_line(Line::styled(l, p.dim()), w))
        .collect()
}

pub(crate) fn heading(text: String, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(text, p.dim()), w)
}

fn hue(level: &str, p: Palette) -> ratatui::style::Style {
    match level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => ratatui::style::Style::new(),
    }
}

pub(crate) fn failed(why: &str, p: Palette, w: usize) -> Line<'static> {
    clip_line(Line::styled(why.to_string(), p.bad()), w)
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

/// Switches: the machine mode and the holds, and a line to the Flow tab, where each stage's switch is
/// (the stage holds in force named on it). Read-only here.
fn switches(l: &Live, p: Palette, w: usize) -> Vec<Line<'static>> {
    let held = match l.holds.on_flow.as_slice() {
        [] => String::new(),
        on => format!(" (held now: {})", on.join(", ")),
    };
    let mut out = hint(
        &format!("Each stage's switch is on its connector on the Flow tab{held}."),
        p,
        w,
    );
    out.push(Line::raw(""));
    out.push(heading("MACHINE MODE".into(), p, w));
    mode_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading(format!("HOLDS  {}", l.holds.rows.len()), p, w));
    holds_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.extend(hint("Change these in agent-web's Settings, or with agent-hold (runners stops every runner) and machine-mode.", p, w));
    out
}

/// Watches: each Sentinel watch's state, pause and quarantine. Read-only here.
fn watches(l: &Live, p: Palette, w: usize) -> Vec<Line<'static>> {
    let ws = &l.watches;
    let mut out = vec![heading(
        format!(
            "WATCHES  {} tripped, {} paused, {} quarantined",
            ws.tripped, ws.paused, ws.quarantined
        ),
        p,
        w,
    )];
    watches_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.extend(hint(
        "Change these in agent-web's Settings, or with watch-companion-loop pause and quarantine.",
        p,
        w,
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_page::{ProjectRow, ProjectsGroup, Tally};

    fn item(key: &str, value: &str, overridden: bool, note: &str, level: &'static str) -> Item {
        Item {
            key: key.into(),
            value_text: value.into(),
            source_text: if overridden { "override" } else { "default" }.into(),
            default_text: "200".into(),
            range: "0 to 1000".into(),
            overridden,
            note: Shown::note(note),
            level: level.into(),
            ..Item::default()
        }
    }

    fn group(id: &str, title: &str, inner: &'static str, items: Vec<Item>) -> Group {
        Group {
            id: id.into(),
            title: Shown::name(title),
            inner: inner.into(),
            items,
            runners: vec![],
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
            groups: vec![
                group(
                    "pace",
                    "Pace",
                    "fleet",
                    vec![
                    item(
                        "pace.BURN_OVER_PCT",
                        "400",
                        true,
                        "a standing override is a second default: settings promote pace.BURN_OVER_PCT makes it the default, settings end pace.BURN_OVER_PCT drops it",
                        "warn",
                    ),
                    item("pace.RESERVE_PCT", "10", false, "", "ok"),
                    ],
                ),
                group("dispatch", "Dispatch", "dispatch", vec![item("dispatch.FILL_MAX", "4", false, "", "ok")]),
                group("kpi", "KPI bars", "bars", vec![item("kpi.judge_precision_min", "90", false, "", "ok")]),
            ],
            projects: ProjectsGroup {
                error: None,
                rows: vec![
                    ProjectRow {
                        profile: "bnb".into(),
                        name: "shape-city".into(),
                        intake: "paused".into(),
                        inbox: "on".into(),
                        dispatch: "off".into(),
                        share: Some(30),
                        prio: "focus".into(),
                        focus_until: "12-01 14:30".into(),
                        ..ProjectRow::default()
                    },
                    ProjectRow {
                        profile: "bnb".into(),
                        name: "demo".into(),
                        intake: "open".into(),
                        inbox: "on".into(),
                        dispatch: "on".into(),
                        ..ProjectRow::default()
                    },
                ],
                ..ProjectsGroup::default()
            },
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
    fn fleet_shows_its_groups_the_tally_and_a_stale_override_note_and_nothing_else() {
        let s = text(&lines(Some(&read_of(page())), "", Palette::default(), 100));
        assert!(s.lines().all(|l| l.chars().count() <= 100), "{s}");
        assert!(
            s.lines().next().unwrap().contains("[Fleet]"),
            "no word opens Fleet: {s}"
        );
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
        // the other inner tabs' parts are not drawn
        assert!(!s.contains("QUEUE") && !s.contains("bnb/shape-city"), "{s}");
        // Flow's dispatch panel draws the dispatch group, not Fleet
        assert!(!s.contains("dispatch.FILL_MAX"), "{s}");
        assert!(!s.contains("MACHINE MODE") && !s.contains("WATCHES"), "{s}");
    }

    #[test]
    fn runners_draws_one_line_per_runner_and_names_each_changed_key() {
        let key = |k: &str, v: &str, changed: bool| item(k, v, changed, "", "ok");
        let mut g = group(
            "runners",
            "Runners",
            "fleet",
            vec![
                key("runner.ask-judge.ENABLED", "yes", false),
                key("runner.ask-judge.BUDGET_CALL_USD", "0.5", false),
                key("runner.ask-judge.PRECEDENTS", "5", false),
                key("runner.shepherd.ENABLED", "no", true),
                key("runner.shepherd.FLEET_SHEPHERD_STUCK_MIN", "45", true),
            ],
        );
        g.runners = hub_core::settings_page::runners_of(&g.items);
        assert_eq!(
            g.runners
                .iter()
                .map(|r: &RunnerRow| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ask-judge", "shepherd"]
        );
        let page = Page {
            groups: vec![g],
            ..Page::default()
        };
        let s = text(&lines(Some(&read_of(page)), "", Palette::default(), 100));
        assert!(s.lines().all(|l| l.chars().count() <= 100), "{s}");
        assert!(s.contains("RUNNERS  2 runners"), "{s}");
        let row = |id: &str| {
            s.lines()
                .find(|l| l.trim_start().starts_with(id))
                .unwrap_or_default()
                .to_string()
        };
        let cells = |id: &str| {
            row(id)
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            cells("ask-judge"),
            ["ask-judge", "yes", "0.5", "default", "3"],
            "{s}"
        );
        assert_eq!(
            cells("shepherd"),
            ["shepherd", "no", "-", "2", "changed", "2"],
            "{s}"
        );
        assert!(
            s.contains("runner.shepherd.FLEET_SHEPHERD_STUCK_MIN = 45 (override)")
                && s.contains("runner.shepherd.ENABLED = no (override)"),
            "every changed key names its source: {s}"
        );
        // the control: an unchanged key, tuning or switch, gets no line of its own
        assert!(
            !s.contains("runner.ask-judge.PRECEDENTS") && !s.contains("runner.ask-judge.ENABLED ="),
            "{s}"
        );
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
        use hub_core::settings_live::{HoldRow, Holds, Mode, Quarantine, WatchRow, Watches};
        let holds = Holds {
            rows: vec![HoldRow {
                resource: "dispatch".into(),
                kind: "resource".into(),
                by: "human".into(),
                since: "Mon 30 Nov 08:00".into(),
                until: "Mon 30 Nov 12:00".into(),
                reason: Shown::note("deploy window"),
                can_release: true,
                level: "ok",
                ..HoldRow::default()
            }],
            on_flow: vec!["promote".into()],
            ..Holds::default()
        };
        Live {
            holds,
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
    fn switches_show_the_mode_and_the_holds_and_watches_the_watches() {
        let r = Read {
            page: page(),
            live: live(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(s.contains("quiet (low), set by hand"), "{s}");
        assert!(s.contains("the clock wants full"), "{s}");
        assert!(s.contains("HOLDS  1") && s.contains("deploy window"), "{s}");
        // A stage's switch is on Flow: one line there, naming the held one, and no stage table.
        assert!(
            s.contains("on the Flow tab (held now: promote)") && !s.contains("STAGES"),
            "{s}"
        );
        assert!(!s.contains("disk-full") && !s.contains("PACE"), "{s}");
        let s = text(&lines(Some(&r), "watches", Palette::default(), 120));
        assert!(
            s.contains("WATCHES  1 tripped, 1 paused, 1 quarantined") && s.contains("disk-full"),
            "{s}"
        );
        assert!(s.contains("waits on the vendor"), "{s}");
        assert!(!s.contains("MACHINE MODE"), "{s}");
        // Negative control: a fleet with nothing held says so.
        let r = Read {
            page: page(),
            live: Live::default(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(
            s.contains("none held") && !s.contains("deploy window"),
            "{s}"
        );
    }

    #[test]
    fn a_registry_that_cannot_be_read_does_not_hide_the_switches() {
        let r = Read {
            page: Page {
                error: Some("settings: boom".into()),
                ..page()
            },
            live: live(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(s.contains("MACHINE MODE") && !s.contains("boom"), "{s}");
        assert!(failed_read(&r, "fleet") && !failed_read(&r, "switches"));
    }

    #[test]
    fn bars_draws_the_kpi_bars_and_fleet_does_not() {
        let fleet = text(&lines(Some(&read_of(page())), "", Palette::default(), 100));
        assert!(!fleet.contains("kpi.judge_precision_min"), "{fleet}");
        let bars = text(&lines(
            Some(&read_of(page())),
            "bars",
            Palette::default(),
            100,
        ));
        assert!(bars.lines().next().unwrap().contains("[Bars]"), "{bars}");
        assert!(
            bars.contains("KPI BARS") || bars.contains("KPI bars"),
            "{bars}"
        );
        assert!(bars.contains("kpi.judge_precision_min"), "{bars}");
        assert!(
            !bars.contains("pace.RESERVE_PCT"),
            "Bars draws only the bars: {bars}"
        );
    }

    #[test]
    fn a_word_names_its_inner_tab_and_anything_else_is_fleet() {
        assert_eq!(shown("watches"), "watches");
        assert_eq!(shown("bars"), "bars");
        assert_eq!(shown("set-apps"), "fleet", "Apps is Releases' Flags now");
        assert_eq!(shown("apps"), "fleet");
        assert_eq!(
            shown("set-projects"),
            "fleet",
            "Projects is Flow's dispatch panel now"
        );
        assert_eq!(shown("projects"), "fleet");
        assert_eq!(shown(""), "fleet");
        assert_eq!(shown("nope"), "fleet");
    }
}
