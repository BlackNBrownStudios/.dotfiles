//! The Settings tab: every operator-tunable value the fleet reads at run time
//! (`hub_core::settings_page`, the one read agent-web draws too) and the live switches
//! (`hub_core::settings_live`), under the same four inner tabs as agent-web's Settings
//! (`hub_core::layout`), one shown at a time and stepped with Left and Right. Fleet: the tally and
//! every registry key on one shared table (`hub_core::settings_rows::SettingRow`, its section a
//! column; `datatable`: `/` query, `f` chip, `s`/`S` sort, `x` clear), but the KPI bars, which
//! Bars draws on the same table, and intake's and dispatch's, which the Flow tab's link panels draw
//! (`flowgates`, with each project's switches).
//! Switches: the machine mode and the holds (the `runners` hold stops the runners); each stage's switch is on the Flow tab, which this names. Watches: the Sentinel watches.
//! Read-only here: a value is set, ended and its history read in agent-web's Settings or with the
//! `settings` CLI (the one writer); a switch is changed in agent-web or by its own CLI.

use hub_core::layout;
use hub_core::settings_live::Live;
use hub_core::settings_page::{Group, Item, Page};
use hub_core::settings_rows::{setting_rows, SettingRow};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::{Line, Span};

use crate::datatable::{DataTable, Took};
use crate::fit::{cell, clip_line, wrap, Cell, Table};
use crate::fmt::Palette;
use crate::innertabs;

/// One read of the tab: the registry and the live switches, and Fleet's and Bars' rows built from
/// the registry once per read, not once per frame.
pub struct Read {
    pub page: Page,
    pub live: Live,
    fleet: Vec<SettingRow>,
    bars: Vec<SettingRow>,
}

impl Read {
    pub fn of(page: Page, live: Live) -> Read {
        Read {
            fleet: setting_rows(&page.groups, "fleet"),
            bars: setting_rows(&page.groups, "bars"),
            page,
            live,
        }
    }
}

pub fn read(runner: &dyn hub_core::session_actions::Runner) -> Read {
    Read::of(
        hub_core::settings_page::read(runner),
        hub_core::settings_live::read(runner),
    )
}

/// Fleet's and Bars' views, each its own query, chip and sort, as agent-web keeps them under the
/// view keys `f` and `k`. The page scrolls as before: the tables keep no selection, since nothing
/// is set from the hub.
#[derive(Debug, Default)]
pub struct Tables {
    pub fleet: DataTable,
    pub bars: DataTable,
}

impl Tables {
    fn of(&self, on: &str) -> Option<&DataTable> {
        match shown(on) {
            "fleet" => Some(&self.fleet),
            "bars" => Some(&self.bars),
            _ => None,
        }
    }

    /// The footer on inner tab `on`: the query's keys while one is typed, the table's keys on
    /// Fleet and Bars, the page's on Switches and Watches; `tabs` names the tab keys.
    pub fn footer(&self, on: &str, tabs: &str) -> String {
        let table = match self.of(on) {
            Some(t) if t.typing.is_some() => return crate::app::QUERY_HINT.into(),
            Some(_) => "/ query  f state  s sort  S asc/desc  x clear  ",
            None => "",
        };
        format!("<-/-> part  {table}j/k PgUp/PgDn scroll  r refresh  {tabs}/Tab pages  q quit")
    }

    /// One key on inner tab `on`'s table over the rows `read` holds: what it did (`Took::No` on
    /// Switches and Watches, and for any key not the table's). Esc with nothing typed clears a
    /// view that is not the table's own, and is not the table's once it is. `f` steps only the
    /// chips drawn (`SettingRow` hides an empty one), so it waits for a read.
    pub fn key(&mut self, on: &str, k: KeyEvent, read: Option<&Read>) -> Took {
        let (t, rows) = match shown(on) {
            "fleet" => (&mut self.fleet, read.map(|r| &r.fleet)),
            "bars" => (&mut self.bars, read.map(|r| &r.bars)),
            _ => return Took::No,
        };
        // A Ctrl or Alt chord is never one of the table's letters, nor text for its query.
        if k.modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Took::No;
        }
        if t.typing.is_some() {
            return t.key::<SettingRow>(k.code);
        }
        match k.code {
            KeyCode::Esc if t.is_default() => Took::No,
            KeyCode::Esc => {
                t.clear();
                Took::View
            }
            KeyCode::Char('f') => match rows {
                Some(rows) => {
                    t.view.cycle_shown(rows);
                    t.sel = 0;
                    Took::View
                }
                None => Took::No,
            },
            code => t.key::<SettingRow>(code),
        }
    }
}

/// `--once --tab settings [part]`: the inner tab a word names (Fleet without one) as plain lines;
/// the exit code is 1 when that part's read failed.
pub fn print(section: Option<&str>, p: Palette, w: usize, out: &mut impl std::io::Write) -> i32 {
    let on = shown(section.unwrap_or_default());
    let r = read(&hub_core::session_actions::System);
    for l in lines(Some(&r), on, &Tables::default(), p, w) {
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

/// The inner tab a word opens: an inner id or a section id; anything else is the first, Fleet.
pub fn shown(word: &str) -> &'static str {
    layout::inner_tab(innertabs::of("settings"), Some(word)).map_or("", |i| i.id)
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

/// One key of a Flow panel's group table: key, value, source, default and range.
fn row(i: &Item, p: Palette) -> Vec<Cell> {
    let level = hue(&i.level, p);
    let source = if i.overridden {
        ratatui::style::Style::new()
    } else {
        p.dim()
    };
    vec![
        cell(i.key.clone(), p.head()),
        cell(i.value_str.clone(), level),
        cell(i.source_text.full(), source),
        i.default_str.clone().into(),
        cell(i.range.full(), p.dim()),
    ]
}

/// The body: the strip, then only the open inner tab (`on`; an unknown one is Fleet), Fleet and
/// Bars through the view `tables` holds for them.
pub fn lines(
    read: Option<&Read>,
    on: &str,
    tables: &Tables,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let on = shown(on);
    let mut out = vec![innertabs::strip(innertabs::of("settings"), on, &[], p, w)];
    let Some(read) = read else {
        out.push(Line::styled("Reading the settings...", p.dim()));
        return out;
    };
    out.extend(match on {
        "switches" => switches(&read.live, p, w),
        "watches" => watches(&read.live, p, w),
        "bars" => bars(read, &tables.bars, p, w),
        _ => registry(read, &tables.fleet, p, w),
    });
    out
}

/// Fleet: the tally, then every key Fleet draws on its table.
fn registry(read: &Read, t: &DataTable, p: Palette, w: usize) -> Vec<Line<'static>> {
    let page = &read.page;
    if let Some(why) = &page.error {
        return vec![failed(why.full(), p, w)];
    }
    let mut out = vec![tally(page, p, w), Line::raw("")];
    out.extend(table(&read.fleet, t, p, w));
    out.extend(hint(
        "Set or end a value in agent-web's Settings, or with `settings set KEY` and `settings end KEY`.",
        p,
        w,
    ));
    out
}

/// Bars: the scorecard's bars, the registry's KPI section, on the same table as Fleet's rows.
fn bars(read: &Read, t: &DataTable, p: Palette, w: usize) -> Vec<Line<'static>> {
    if let Some(why) = &read.page.error {
        return vec![failed(why.full(), p, w)];
    }
    let mut out = table(&read.bars, t, p, w);
    out.extend(hint(
        "Only the human moves a bar: in agent-web's Settings, or with `settings set`.",
        p,
        w,
    ));
    out
}

/// `SettingRow::COLUMNS` in capitals, in its order, so the sort mark lands by index; then the key,
/// which the `settings` CLI takes and a search finds too.
const HEAD: [&str; 7] = [
    "SETTING", "SECTION", "VALUE", "SOURCE", "BY", "SINCE", "KEY",
];

/// One registry table under its view: the chips with their counts, the query, the sort and how
/// many rows it keeps, then the rows it keeps, then the notes of those that carry one.
fn table(rows: &[SettingRow], t: &DataTable, p: Palette, w: usize) -> Vec<Line<'static>> {
    let shown = t.view.apply(rows);
    let mut status = t.status(rows, p);
    status.push(Span::styled(
        format!("    {} of {}", shown.len(), rows.len()),
        p.dim(),
    ));
    let mut out = vec![clip_line(Line::from(status), w)];
    out.extend(DataTable::legend::<SettingRow>(p, w));
    if shown.is_empty() {
        let why = if rows.is_empty() {
            "no setting here"
        } else {
            "nothing matches (/ query, f state, x clears)"
        };
        out.push(Line::styled(why, p.dim()));
        out.push(Line::raw(""));
        return out;
    }
    out.extend(
        Table {
            header: HEAD.to_vec(),
            rows: shown.iter().map(|r| setting_cells(r, p)).collect(),
            // the setting, its value and where it came from stay; who and when drop first, then
            // the key, then the section
            keep: vec![0, 2, 3, 1, 6, 5, 4],
            cap: vec![(0, 32), (1, 22), (3, 28), (6, 44)],
            right: vec![2],
            mark: t.mark::<SettingRow>(),
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.extend(notes(shown.iter().map(|r| &r.item), p, w));
    out.push(Line::raw(""));
    out
}

/// One row's cells in `HEAD`'s order: the value in its level's hue, a locked row's value the word,
/// a source off its default plain and the default dim.
fn setting_cells(r: &SettingRow, p: Palette) -> Vec<Cell> {
    let i = &r.item;
    let value = if i.kind == "locked" {
        cell("locked", p.dim())
    } else {
        cell(i.value_str.clone(), hue(&i.level, p))
    };
    vec![
        cell(i.label.full(), p.head()),
        cell(r.section.full(), p.dim()),
        value,
        cell(
            i.source_text.full(),
            if i.overridden {
                ratatui::style::Style::new()
            } else {
                p.dim()
            },
        ),
        cell(i.by.clone(), p.dim()),
        cell(i.since.clone(), p.dim()),
        cell(i.key.clone(), p.dim()),
    ]
}

/// The registry groups the `inner` panel draws (Flow's `intake` or `dispatch`), by `Group::inner`
/// (`settings_page::inner_of`), as agent-web splits them: each one's heading, table and the notes
/// of the settings that carry one (a stale override, an unreadable value).
pub(crate) fn groups(page: &Page, inner: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for g in page.groups.iter().filter(|g| g.inner == inner) {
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
    out.extend(notes(&g.items, p, w));
    out.push(Line::raw(""));
    out
}

/// The note under each setting that carries one (a stale override, an unreadable value).
fn notes<'a>(
    items: impl IntoIterator<Item = &'a Item>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    for i in items.into_iter().filter(|i| !i.note.is_empty()) {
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
        out.push(failed(e.full(), p, w));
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
        out.push(failed(e.full(), p, w));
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
        out.push(failed(e.full(), p, w));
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
                            cell(r.watch.clone(), p.head()),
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
        let source = if overridden { "override" } else { "default" };
        Item {
            key: key.into(),
            label: Shown::name(&key.rsplit('.').next().unwrap_or(key).to_lowercase()),
            value_str: value.into(),
            source: source.into(),
            source_text: Shown::sub(source),
            by: if overridden { "hand" } else { "-" }.into(),
            since: "-".into(),
            default_str: "200".into(),
            range: Shown::sub("0 to 1000"),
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
                        project: "shape-city".into(),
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
                        project: "demo".into(),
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
        Read::of(page, Live::default())
    }

    fn text(l: &[Line<'static>]) -> String {
        l.iter()
            .map(crate::fit::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn fleet_is_one_table_of_its_keys_with_the_tally_and_a_stale_override_note() {
        let s = text(&lines(
            Some(&read_of(page())),
            "",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        assert!(
            s.lines().next().unwrap().contains("[Fleet]"),
            "no word opens Fleet: {s}"
        );
        assert!(
            s.contains("2 settings, 1 off default, 0 windows, 1 stale"),
            "{s}"
        );
        // one table, its section a column: no heading per section
        assert!(s.contains("SETTING") && s.contains("SECTION"), "{s}");
        assert!(!s.contains("PACE  2 settings"), "{s}");
        assert!(
            s.contains("all 2  changed 1") && s.contains("2 of 2"),
            "{s}"
        );
        let row = s.lines().find(|l| l.contains("pace.RESERVE_PCT")).unwrap();
        assert!(row.contains("reserve_pct") && row.contains("Pace"), "{s}");
        assert!(s.contains("settings promote pace.BURN_OVER_PCT"), "{s}");
        // the control: a setting with no note adds no note line
        assert_eq!(s.matches("pace.RESERVE_PCT").count(), 1, "{s}");
        // the other inner tabs' parts are not drawn
        assert!(!s.contains("QUEUE") && !s.contains("bnb/shape-city"), "{s}");
        // Flow's dispatch panel draws the dispatch group, not Fleet
        assert!(!s.contains("dispatch.FILL_MAX"), "{s}");
        assert!(!s.contains("MACHINE MODE") && !s.contains("WATCHES"), "{s}");
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::from(KeyCode::Char(c))
    }

    fn typed(t: &mut Tables, on: &str, q: &str) {
        assert_eq!(t.key(on, key('/'), None), Took::Typing);
        for c in q.chars() {
            assert_eq!(t.key(on, key(c), None), Took::Typing);
        }
        assert!(t.of(on).is_some_and(|t| t.typing.is_some()));
        assert_eq!(t.key(on, KeyEvent::from(KeyCode::Enter), None), Took::View);
    }

    #[test]
    fn fleet_takes_the_shared_table_keys_and_keeps_its_view_apart_from_bars() {
        let r = read_of(page());
        let draw = |t: &Tables, on: &str| text(&lines(Some(&r), on, t, Palette::default(), 120));
        let mut t = Tables::default();
        // a word of the key finds its row, and only it
        typed(&mut t, "fleet", "reserve");
        let s = draw(&t, "fleet");
        assert!(
            s.contains("pace.RESERVE_PCT") && s.contains("1 of 2"),
            "{s}"
        );
        assert!(
            !s.contains("pace.BURN_OVER_PCT ") && s.contains("/reserve"),
            "{s}"
        );
        // the chip: changed keeps only the override
        assert_eq!(
            t.key("fleet", KeyEvent::from(KeyCode::Esc), Some(&r)),
            Took::View
        );
        assert_eq!(t.key("fleet", key('f'), Some(&r)), Took::View);
        let s = draw(&t, "fleet");
        assert!(
            s.contains("1 of 2") && !s.contains("pace.RESERVE_PCT"),
            "{s}"
        );
        // the section is a facet the query names
        t.fleet.clear();
        typed(&mut t, "fleet", "section:pace");
        assert!(draw(&t, "fleet").contains("2 of 2"));
        t.fleet.clear();
        typed(&mut t, "fleet", "section:hooks");
        let s = draw(&t, "fleet");
        assert!(s.contains("nothing matches") && s.contains("0 of 2"), "{s}");
        // Bars keeps its own view, and Switches has no table
        assert!(t.bars.is_default() && draw(&t, "bars").contains("1 of 1"));
        assert_eq!(t.key("switches", key('/'), Some(&r)), Took::No);
        assert!(t.of("switches").is_none());
        assert!(
            !t.footer("switches", "0-9").contains("/ query"),
            "no table, no table keys"
        );
        assert!(t
            .footer("bars", "0-9")
            .contains("<-/-> part  / query  f state"));
        // Esc clears a view not the table's own, then gives the key back
        assert_eq!(
            t.key("fleet", KeyEvent::from(KeyCode::Esc), Some(&r)),
            Took::View
        );
        assert_eq!(
            t.key("fleet", KeyEvent::from(KeyCode::Esc), Some(&r)),
            Took::No
        );
        // a chord is never the table's
        let ctrl_f = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL);
        assert_eq!(t.key("fleet", ctrl_f, Some(&r)), Took::No);
    }

    #[test]
    fn a_header_sort_marks_its_column_and_orders_the_rows() {
        let r = read_of(page());
        let mut t = Tables::default();
        while t.fleet.view.sort != "value" {
            assert_eq!(t.key("fleet", key('s'), Some(&r)), Took::View);
        }
        let s = text(&lines(Some(&r), "", &t, Palette::default(), 120));
        let at = |k: &str| s.find(k).unwrap();
        let head = s.lines().find(|l| l.contains("SETTING")).unwrap();
        assert!(head.contains("VALUE ^") || head.contains("VALUE v"), "{s}");
        // the rows follow the column's direction, and `S` turns them round
        let up = head.contains("VALUE ^");
        assert_eq!(at("pace.RESERVE_PCT") < at("pace.BURN_OVER_PCT"), up, "{s}");
        t.key("fleet", key('S'), Some(&r));
        let s = text(&lines(Some(&r), "", &t, Palette::default(), 120));
        let at = |k: &str| s.find(k).unwrap();
        assert_eq!(
            at("pace.RESERVE_PCT") < at("pace.BURN_OVER_PCT"),
            !up,
            "{s}"
        );
    }

    #[test]
    fn an_unread_registry_says_so_and_a_failed_read_says_why() {
        let s = text(&lines(None, "", &Tables::default(), Palette::default(), 80));
        assert!(s.contains("Reading the settings"), "{s}");
        let bad = Page {
            error: Some(Shown::note("settings: boom")),
            ..Page::default()
        };
        let s = text(&lines(
            Some(&read_of(bad)),
            "",
            &Tables::default(),
            Palette::default(),
            80,
        ));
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
                    watch: "disk-full".into(),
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
        let r = Read::of(page(), live());
        let s = text(&lines(
            Some(&r),
            "switches",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(s.contains("quiet (low), set by hand"), "{s}");
        assert!(s.contains("the clock wants full"), "{s}");
        assert!(s.contains("HOLDS  1") && s.contains("deploy window"), "{s}");
        // A stage's switch is on Flow: one line there, naming the held one, and no stage table.
        assert!(
            s.contains("on the Flow tab (held now: promote)") && !s.contains("STAGES"),
            "{s}"
        );
        assert!(!s.contains("disk-full") && !s.contains("PACE"), "{s}");
        let s = text(&lines(
            Some(&r),
            "watches",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("WATCHES  1 tripped, 1 paused, 1 quarantined") && s.contains("disk-full"),
            "{s}"
        );
        assert!(s.contains("waits on the vendor"), "{s}");
        assert!(!s.contains("MACHINE MODE"), "{s}");
        // Negative control: a fleet with nothing held says so.
        let r = Read::of(page(), Live::default());
        let s = text(&lines(
            Some(&r),
            "switches",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("none held") && !s.contains("deploy window"),
            "{s}"
        );
    }

    #[test]
    fn a_registry_that_cannot_be_read_does_not_hide_the_switches() {
        let r = Read::of(
            Page {
                error: Some(Shown::note("settings: boom")),
                ..page()
            },
            live(),
        );
        let s = text(&lines(
            Some(&r),
            "switches",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(s.contains("MACHINE MODE") && !s.contains("boom"), "{s}");
        assert!(failed_read(&r, "fleet") && !failed_read(&r, "switches"));
    }

    #[test]
    fn bars_draws_the_kpi_bars_and_fleet_does_not() {
        let fleet = text(&lines(
            Some(&read_of(page())),
            "",
            &Tables::default(),
            Palette::default(),
            100,
        ));
        assert!(!fleet.contains("kpi.judge_precision_min"), "{fleet}");
        let bars = text(&lines(
            Some(&read_of(page())),
            "bars",
            &Tables::default(),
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
