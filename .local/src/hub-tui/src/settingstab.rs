//! The Settings tab: every operator-tunable value the fleet reads at run time
//! (`hub_core::settings_page`, the one read agent-web draws too) and the live switches
//! (`hub_core::settings_live`), under the same six inner tabs as agent-web's Settings
//! (`hub_core::layout`), one shown at a time and stepped with Left and Right. Fleet: the tally and
//! the registry groups. Intake: today's counts, the intake and queue caps and each project's intake
//! and inbox. Projects: each project's dispatch, share and focus. Apps: a pointer, agent-web only.
//! Switches: the fleet pause, the machine mode and the holds. Watches: the Sentinel watches.
//! Read-only here: a value is set, ended and its history read in agent-web's Settings or with the
//! `settings` CLI (the one writer); a switch is changed in agent-web or by its own CLI.

use hub_core::layout::{self, Tab};
use hub_core::settings_live::Live;
use hub_core::settings_page::{Group, IntakeGroup, Item, Page, ProjectRow, ProjectsGroup};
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
    // Apps is a pointer, so it reads nothing.
    let r = (on != "apps").then(|| read(&hub_core::session_actions::System));
    for l in lines(r.as_ref(), on, p, w) {
        let _ = writeln!(out, "{}", crate::fit::plain(&l));
    }
    i32::from(r.is_some_and(|r| failed_read(&r, on)))
}

/// Whether the read the inner tab `on` draws failed.
fn failed_read(r: &Read, on: &str) -> bool {
    let l = &r.live;
    match on {
        "intake" => r.page.error.is_some() || r.page.intake.error.is_some(),
        "projects" => r.page.projects.error.is_some(),
        "switches" => {
            l.stages.error.is_some()
                || l.pause.error.is_some()
                || l.mode.error.is_some()
                || l.holds.error.is_some()
        }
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

/// The Projects inner tab: one row per project with dispatch off, a share or a focus, so a quiet
/// fleet is a short table; the count says how many projects there are.
fn projects(g: &ProjectsGroup, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &g.error {
        return vec![failed(&format!("Projects: {why}"), p, w)];
    }
    let set = |r: &&ProjectRow| r.dispatch == "off" || r.share.is_some() || r.prio == "focus";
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
        "Set these in agent-web's Settings, or with `notes projects`.",
        p,
        w,
    ));
    out
}

/// The Intake inner tab: today's counts, the intake and queue caps, then the projects.
fn intake(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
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
    out.extend(intake_projects(page, p, w));
    out
}

/// One row per project with its intake paused, its inbox off or a row admitted or refused today.
fn intake_projects(page: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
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
    out.extend(hint("Open or close intake and set a project's intake and inbox in agent-web's Settings, or with `settings` and `notes projects`.", p, w));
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

/// The body: the strip, then only the open inner tab (`on`; an unknown one is Fleet).
pub fn lines(read: Option<&Read>, on: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let on = shown(on);
    let mut out = vec![innertabs::strip(tab(), on, &[], p, w)];
    if on == "apps" {
        // Apps reads Forgejo and the cluster, which only agent-web does.
        out.extend(hint("Apps (each app's Forgejo repo and cluster deploy) is drawn in agent-web's Settings only.", p, w));
        return out;
    }
    let Some(read) = read else {
        out.push(Line::styled("Reading the settings...", p.dim()));
        return out;
    };
    out.extend(match on {
        "intake" => intake(&read.page, p, w),
        "projects" => projects(&read.page.projects, p, w),
        "switches" => switches(&read.live, p, w),
        "watches" => watches(&read.live, p, w),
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
    out.extend(groups(page, false, p, w));
    out.extend(hint(
        "Set or end a value in agent-web's Settings, or with `settings set` and `settings end`.",
        p,
        w,
    ));
    out
}

/// The registry groups Intake (`intake`) or Fleet (every other) draws, by `Group::inner`, as
/// agent-web splits them: each one's heading, table and the notes of the settings that carry one
/// (a stale override, an unreadable value).
fn groups(page: &Page, intake: bool, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for g in page
        .groups
        .iter()
        .filter(|g| (g.inner == "intake") == intake)
    {
        out.extend(group(g, p, w));
    }
    out
}

fn group(g: &Group, p: Palette, w: usize) -> Vec<Line<'static>> {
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
    for i in g.items.iter().filter(|i| !i.note.is_empty()) {
        let style = if i.level == "bad" { p.bad() } else { p.warn() };
        for l in wrap(&[format!("{}: {}", i.key, i.note.full())], " ", w) {
            out.push(clip_line(Line::styled(l, style), w));
        }
    }
    out.push(Line::raw(""));
    out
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
    }
}

/// Each pipeline stage's switch: one row per stage of the registry, held or running.
fn stages_lines(l: &Live, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
    let st = &l.stages;
    if let Some(e) = &st.error {
        out.push(failed(e, p, w));
    }
    if st.rows.is_empty() {
        return;
    }
    out.extend(
        Table {
            header: vec!["STAGE", "FROM -> TO", "STATE", "BY", "SINCE", "WHY"],
            rows: st
                .rows
                .iter()
                .map(|r| {
                    let (state, by, since, why) = match &r.held {
                        Some(h) => (
                            cell("held".to_string(), p.warn()),
                            h.by.clone(),
                            h.since.clone(),
                            h.reason.text().to_string(),
                        ),
                        None => (
                            "running".into(),
                            String::new(),
                            String::new(),
                            String::new(),
                        ),
                    };
                    vec![
                        cell(r.stage.clone(), p.head()),
                        r.path.clone().into(),
                        state,
                        by.into(),
                        since.into(),
                        why.into(),
                    ]
                })
                .collect(),
            keep: vec![0, 2, 1, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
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

/// Switches: each stage's switch, the fleet pause, the machine mode and the holds. Read-only here.
fn switches(l: &Live, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![heading(format!("STAGES  {}", l.stages.rows.len()), p, w)];
    stages_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading("FLEET PAUSE".into(), p, w));
    pause_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading("MACHINE MODE".into(), p, w));
    mode_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.push(heading(format!("HOLDS  {}", l.holds.rows.len()), p, w));
    holds_lines(l, p, w, &mut out);
    out.push(Line::raw(""));
    out.extend(hint("Change these in agent-web's Settings, or with agent-hold (a stage's hold), agentctl pause and machine-mode.", p, w));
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
    use hub_core::settings_page::Tally;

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
                ..Group::default()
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

    /// [`page`] with the queue cap, today's counts and a project with nothing set or counted.
    fn intake_page() -> Page {
        let mut pg = page();
        pg.groups.push(Group {
            id: "queue".into(),
            title: Shown::name("Queue"),
            inner: "intake",
            items: vec![item("queue.cap", "30", false, "", "ok")],
        });
        pg.intake = IntakeGroup {
            date: "2026-12-01".into(),
            admitted: 3,
            refused: 2,
            rows: vec![hub_core::settings_page::IntakeDay {
                project: "demo".into(),
                admitted: 3,
                refused: 2,
            }],
            ..IntakeGroup::default()
        };
        pg.projects.rows.push(ProjectRow {
            profile: "home".into(),
            name: "quiet".into(),
            intake: "open",
            inbox: "on",
            dispatch: "on",
            ..ProjectRow::default()
        });
        pg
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
        let s = text(&lines(
            Some(&read_of(intake_page())),
            "",
            Palette::default(),
            100,
        ));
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
        assert!(!s.contains("FLEET PAUSE") && !s.contains("WATCHES"), "{s}");
    }

    #[test]
    fn intake_shows_the_caps_the_counts_and_each_paused_or_counted_project() {
        let s = text(&lines(
            Some(&read_of(intake_page())),
            "intake",
            Palette::default(),
            120,
        ));
        assert!(s.lines().next().unwrap().contains("[Intake]"), "{s}");
        assert!(
            s.contains("today (2026-12-01): 3 admitted, 2 refused"),
            "{s}"
        );
        assert!(
            s.contains("QUEUE  1 settings") && s.contains("queue.cap"),
            "{s}"
        );
        assert!(!s.contains("PACE"), "Fleet's group is not Intake's: {s}");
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
        // A registry with no cap group says so on Intake instead of drawing none.
        let s = text(&lines(
            Some(&read_of(page())),
            "intake",
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("No intake or queue group in the settings registry"),
            "{s}"
        );
    }

    #[test]
    fn projects_shows_dispatch_share_and_focus_of_each_project_with_one_set() {
        let s = text(&lines(
            Some(&read_of(page())),
            "set-projects",
            Palette::default(),
            100,
        ));
        assert!(
            s.lines().next().unwrap().contains("[Projects]"),
            "a section opens its tab: {s}"
        );
        assert!(s.contains("2 projects, 1 with a switch set"), "{s}");
        assert!(s.contains("bnb/shape-city") && s.contains("30%"), "{s}");
        assert!(s.contains("until 12-01 14:30"), "{s}");
        assert!(!s.contains("bnb/demo") && !s.contains("INTAKE"), "{s}");
        assert!(!s.contains("PACE"), "{s}");
    }

    #[test]
    fn apps_is_a_pointer_to_agent_web_drawn_before_any_read() {
        let s = text(&lines(None, "apps", Palette::default(), 120));
        assert!(s.lines().next().unwrap().contains("[Apps]"), "{s}");
        assert!(s.contains("agent-web's Settings only"), "{s}");
        assert!(!s.contains("Reading the settings"), "{s}");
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
            }],
            ..Holds::default()
        };
        Live {
            stages: hub_core::stage_switch::Stages::of(Ok(agent_core::stages::fixture()), &holds),
            holds,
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
    fn switches_show_the_pause_the_mode_and_the_holds_and_watches_the_watches() {
        let r = Read {
            page: page(),
            live: live(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(
            s.contains("paused since Mon 30 Nov 07:00 (rebooting)"),
            "{s}"
        );
        assert!(s.contains("quiet (low), set by hand"), "{s}");
        assert!(s.contains("the clock wants full"), "{s}");
        assert!(s.contains("HOLDS  1") && s.contains("deploy window"), "{s}");
        // One row per registry stage; the held one says so.
        let n = agent_core::stages::fixture().stages.len();
        assert!(s.contains(&format!("STAGES  {n}")), "{s}");
        assert!(
            s.contains("agent backlog -> up next") && s.contains("held"),
            "{s}"
        );
        assert!(!s.contains("disk-full") && !s.contains("PACE"), "{s}");
        let s = text(&lines(Some(&r), "watches", Palette::default(), 120));
        assert!(
            s.contains("WATCHES  1 tripped, 1 paused, 1 quarantined") && s.contains("disk-full"),
            "{s}"
        );
        assert!(s.contains("waits on the vendor"), "{s}");
        assert!(!s.contains("FLEET PAUSE"), "{s}");
        // Negative control: a fleet that runs, with nothing held, says so.
        let r = Read {
            page: page(),
            live: Live::default(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(s.contains("running") && s.contains("none held"), "{s}");
    }

    #[test]
    fn a_registry_that_cannot_be_read_does_not_hide_the_switches_or_the_projects() {
        let r = Read {
            page: Page {
                error: Some("settings: boom".into()),
                ..intake_page()
            },
            live: live(),
        };
        let s = text(&lines(Some(&r), "switches", Palette::default(), 120));
        assert!(s.contains("FLEET PAUSE") && !s.contains("boom"), "{s}");
        assert!(failed_read(&r, "fleet") && !failed_read(&r, "switches"));
        let s = text(&lines(Some(&r), "projects", Palette::default(), 120));
        assert!(s.contains("bnb/shape-city"), "{s}");
        let s = text(&lines(Some(&r), "intake", Palette::default(), 120));
        assert!(
            s.contains("settings: boom") && s.contains("bnb/demo"),
            "{s}"
        );
    }

    #[test]
    fn a_word_names_its_inner_tab_and_anything_else_is_fleet() {
        assert_eq!(shown("watches"), "watches");
        assert_eq!(shown("set-apps"), "apps");
        assert_eq!(shown(""), "fleet");
        assert_eq!(shown("nope"), "fleet");
    }
}
