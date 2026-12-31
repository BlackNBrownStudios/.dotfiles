//! The Settings tab: every operator-tunable value the fleet reads at run time
//! (`hub_core::settings_page`) and the live switches (`hub_core::settings_live`), described once in
//! `hub_core::settings_view` and drawn by `pagedraw` as agent-web draws them, under the same inner tabs as agent-web's Settings
//! (`hub_core::layout`), one shown at a time and stepped with Left and Right. Fleet: the tally and
//! every registry key on one shared table (`hub_core::settings_rows::SettingRow`, its section a
//! column; `datatable`: `/` query, `f` chip, `s`/`S` sort, `x` clear), but intake's and dispatch's,
//! which the Flow tab's link panels draw (`flowgates`, with each project's switches).
//! Switches: the machine mode and the holds (the `runners` hold stops the runners); each stage's switch is on the Flow tab, which this names. A Sentinel watch's pause and quarantine are on the Alerts tab's Watches.
//! Read-only here: a value is set, ended and its history read in agent-web's Settings or with the
//! `settings` CLI (the one writer); a switch is changed in agent-web or by its own CLI.

use hub_core::settings_live::{HoldRow, Live};
use hub_core::settings_page::Page;
use hub_core::settings_rows::{setting_rows, SettingRow};
use hub_core::{layout, settings_view};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;

use crate::datatable::{DataTable, Took};
use crate::fmt::Palette;
use crate::innertabs;
use crate::pagedraw::{Draw, Keyed};

/// One read of the tab: the registry and the live switches, and Fleet's rows built from the
/// registry once per read, not once per frame.
pub struct Read {
    pub page: Page,
    pub live: Live,
    fleet: Vec<SettingRow>,
}

impl Read {
    pub fn of(page: Page, live: Live) -> Read {
        Read {
            fleet: setting_rows(&page.groups, "fleet"),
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

/// Fleet's view, its own query, chip and sort, as agent-web keeps it under the view keys `f`. The page scrolls as before: the tables keep no selection, since nothing
/// is set from the hub.
#[derive(Debug, Default)]
pub struct Tables {
    pub fleet: DataTable,
}

impl Tables {
    fn of(&self, on: &str) -> Option<&DataTable> {
        match shown(on) {
            "fleet" => Some(&self.fleet),
            _ => None,
        }
    }

    /// The footer on inner tab `on`: the query's keys while one is typed, the table's keys on
    /// Fleet, the page's on Switches and Watches; `tabs` names the tab keys.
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
        _ => r.page.error.is_some(),
    }
}

/// The inner tab a word opens: an inner id or a section id; anything else is the first, Fleet.
pub fn shown(word: &str) -> &'static str {
    layout::inner_tab(innertabs::of("settings"), Some(word)).map_or("", |i| i.id)
}

/// The body: the strip, then only the open inner tab (`on`; an unknown one is Fleet), as
/// `hub_core::settings_view` describes it for both hubs, Fleet through the view `tables` holds.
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
    // The page scrolls, so every row is drawn.
    let mut draw = Draw {
        fold: usize::MAX,
        ..Draw::plain(p, w)
    };
    if on == "switches" {
        let rows: Vec<&HoldRow> = read.live.holds.rows.iter().collect();
        for s in settings_view::switches(&read.live, &rows, None) {
            draw.section(&s, &mut out);
        }
        return out;
    }
    let t = &tables.fleet;
    let (kept, summary) = t.view.summary(&read.fleet);
    draw.keyed = Some(Keyed {
        id: settings_view::FLEET_ID,
        typing: t.typing.as_deref(),
        keys: "/ query  f state  s/S sort  x clear",
    });
    draw.section(
        &settings_view::fleet(&read.page, &kept, Some(summary)),
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_page::{Group, Item, ProjectRow, ProjectsGroup, Tally};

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
                        "pace.EXAMPLE_PCT",
                        "400",
                        true,
                        "a standing override is a second default: settings promote pace.EXAMPLE_PCT makes it the default, settings end pace.EXAMPLE_PCT drops it",
                        "warn",
                    ),
                    item("pace.RESERVE_PCT", "10", false, "", "ok"),
                    ],
                ),
                group("dispatch", "Dispatch", "dispatch", vec![item("dispatch.FILL_MAX", "4", false, "", "ok")]),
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
            s.contains("Settings 2") && s.contains("Off default 1") && s.contains("Stale 1"),
            "{s}"
        );
        // one table, its section a column: no heading per section
        let head = s
            .lines()
            .find(|l| l.to_lowercase().contains("setting "))
            .unwrap();
        assert!(head.to_lowercase().contains("section"), "{s}");
        assert!(!s.contains("PACE  2 settings"), "{s}");
        assert!(s.contains("KEYS (2 of 2)") && s.contains("changed"), "{s}");
        let row = s.lines().find(|l| l.contains("pace.RESERVE_PCT")).unwrap();
        assert!(row.contains("reserve_pct") && row.contains("Pace"), "{s}");
        assert!(s.contains("settings promote pace.EXAMPLE_PCT"), "{s}");
        // the control: a setting with no note adds no note line
        assert_eq!(s.matches("pace.RESERVE_PCT").count(), 1, "{s}");
        // the other inner tabs' parts are not drawn
        assert!(!s.contains("QUEUE") && !s.contains("bnb/shape-city"), "{s}");
        // Flow's dispatch panel draws the dispatch group, not Fleet
        assert!(!s.contains("dispatch.FILL_MAX"), "{s}");
        assert!(!s.contains("SWITCHES") && !s.contains("WATCHES"), "{s}");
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
    fn fleet_takes_the_shared_table_keys() {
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
            !s.lines().any(|l| l.starts_with("example_pct")) && s.contains("reserve"),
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
        assert!(s.contains("no row matches") && s.contains("0 of 2"), "{s}");
        // Switches has no table
        assert_eq!(t.key("switches", key('/'), Some(&r)), Took::No);
        assert!(t.of("switches").is_none());
        assert!(
            !t.footer("switches", "0-9").contains("/ query"),
            "no table, no table keys"
        );
        assert!(t
            .footer("fleet", "0-9")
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
        let head = s.lines().find(|l| l.contains("setting ")).unwrap();
        assert!(head.contains("value ^") || head.contains("value v"), "{s}");
        // the rows follow the column's direction, and `S` turns them round
        let up = head.contains("value ^");
        assert_eq!(at("pace.RESERVE_PCT") < at("pace.EXAMPLE_PCT"), up, "{s}");
        t.key("fleet", key('S'), Some(&r));
        let s = text(&lines(Some(&r), "", &t, Palette::default(), 120));
        let at = |k: &str| s.find(k).unwrap();
        assert_eq!(at("pace.RESERVE_PCT") < at("pace.EXAMPLE_PCT"), !up, "{s}");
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
        use hub_core::settings_live::{HoldRow, Holds, Mode};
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
        }
    }

    #[test]
    fn switches_show_the_mode_and_the_holds() {
        let r = Read::of(page(), live());
        let s = text(&lines(
            Some(&r),
            "switches",
            &Tables::default(),
            Palette::default(),
            120,
        ));
        assert!(
            s.contains("quiet") && s.contains("low load, set by hand"),
            "{s}"
        );
        assert!(s.contains("the clock wants full"), "{s}");
        assert!(
            s.contains("HOLDS (1)") && s.contains("deploy window"),
            "{s}"
        );
        // A stage's switch is on Flow: one line there, naming the held one, and no stage table.
        assert!(
            s.contains("on the Flow tab. Held now: promote.") && !s.contains("STAGE "),
            "{s}"
        );
        assert!(!s.contains("PACE"), "{s}");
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
            s.contains("Nothing is held.") && !s.contains("deploy window"),
            "{s}"
        );
        // At 80 columns every line fits and the hold's name stays whole.
        let r = Read::of(page(), live());
        let s = text(&lines(
            Some(&r),
            "switches",
            &Tables::default(),
            Palette::default(),
            80,
        ));
        assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
        assert!(s.contains("dispatch") && s.contains("deploy window"), "{s}");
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
        assert!(s.contains("SWITCHES") && !s.contains("boom"), "{s}");
        assert!(failed_read(&r, "fleet") && !failed_read(&r, "switches"));
    }

    #[test]
    fn at_80_columns_fleet_keeps_each_settings_name_and_key() {
        let s = text(&lines(
            Some(&read_of(page())),
            "",
            &Tables::default(),
            Palette::default(),
            80,
        ));
        assert!(s.lines().all(|l| l.chars().count() <= 80), "{s}");
        let row = s.lines().find(|l| l.contains("reserve_pct")).unwrap();
        assert!(row.contains("10"), "the value stays beside its name: {s}");
        // the control: the key column drops before the name and value do
        assert!(s.contains("example_pct"), "{s}");
    }

    #[test]
    fn a_word_names_its_inner_tab_and_anything_else_is_fleet() {
        assert_eq!(shown("watches"), "fleet", "Watches is Alerts' now");
        assert_eq!(
            shown("bars"),
            "fleet",
            "the KPI bars are no settings (ar-11681)"
        );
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
