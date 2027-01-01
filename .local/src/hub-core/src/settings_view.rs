//! The Settings tab described once for both hubs: Fleet, the tally and every registry key on one
//! shared table (`settings_rows::SettingRow`, its section a column; Flow's link panels draw the
//! same table of their own keys), and Switches, the machine mode and the holds (`settings_live`).
//! The writers are the action table's rows; a control here only says where a hub's own editor
//! stands (agent-web's setting editor, hold form, Release and lease Renew), and the terminal,
//! which sets nothing, says where to change them instead.

use crate::display::Shown;
use crate::links::Link;
use crate::settings_live::{HoldRow, Live};
use crate::settings_page::{Item, Page, Tally};
use crate::settings_rows::SettingRow;
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Head, Part, Row, Run, Section, Table, Tile, Tone};

pub const FLEET_ID: &str = "set-fleet";
pub const FLEET_PRE: &str = "f";
pub const HOLDS_ID: &str = "set-holds";
pub const HOLDS_PRE: &str = "h";
/// A key's typed editor (the input, how long it lasts, Set and End), drawn in place of its value.
pub const VALUE_CTL: &str = "setting";
/// The machine mode's pick, drawn before the mode in force.
pub const MODE_CTL: &str = "live-mode";
/// The fleet lease's Renew, the hold form and a hold's Release.
pub const LEASE_CTL: &str = "live-lease";
pub const HOLD_CTL: &str = "hold-form";
pub const RELEASE_CTL: &str = "hold-release";

const WHERE_SET: &str =
    "Set or end a value in agent-web's Settings, or with `settings set KEY` and `settings end KEY`.";
const WHERE_SWITCHED: &str = "Change these in agent-web's Settings, or with agent-hold (runners stops every runner) and machine-mode.";

/// What is set off its default, and what needs the operator: a tile each, the stale and the
/// unreadable only when there are some.
fn tally(t: &Tally) -> Part {
    let plain = |label: &str, value: String| Tile {
        label: Shown::name(label),
        value: Shown::name(&value),
        hue: "c-other",
        ..Tile::default()
    };
    let mut windows = plain("Windows", t.windows.to_string());
    if !t.next_end_text.is_empty() {
        windows.sub = vec![Run::new(
            &format!("next ends {}", t.next_end_text.full()),
            Tone::Dim,
        )];
    }
    let mut tiles = vec![
        plain("Settings", t.total.to_string()),
        plain("Off default", t.overridden.to_string()),
        windows,
    ];
    if t.stale > 0 {
        let days = t
            .stale_days
            .map_or(String::new(), |d| format!("older than {d} days: "));
        tiles.push(Tile {
            tone: Tone::Warn,
            sub: vec![Run::new(&format!("{days}promote or end each"), Tone::Dim)],
            ..plain("Stale", t.stale.to_string())
        });
    }
    if t.unreadable > 0 {
        tiles.push(Tile {
            tone: Tone::Bad,
            sub: vec![Run::new("a bad row stops its readers", Tone::Dim)],
            ..plain("Unreadable", t.unreadable.to_string())
        });
    }
    Part::Tiles { tiles }
}

/// A reader's level word as a value's tone: ok is plain.
fn level(word: &str) -> Tone {
    match Tone::of(word) {
        Tone::Ok => Tone::Plain,
        t => t,
    }
}

/// A source's tone: an override is set on purpose, a window ends, an unreadable row stops its readers.
fn source_tone(source: &str) -> Tone {
    match source {
        "override" => Tone::Ok,
        "window" => Tone::Warn,
        "unreadable" => Tone::Bad,
        _ => Tone::Dim,
    }
}

/// One key: its label over its description, its section, its value (the web's editor), where it
/// came from, who set it and since when, and the key the `settings` CLI takes.
fn row(r: &SettingRow) -> Row {
    let it = &r.item;
    let desc = it.description.full();
    let mut pills = vec![];
    if it.stale {
        pills.push(Run::new("stale", Tone::Warn));
    }
    if it.who == "human" {
        pills.push(Run::new("human", Tone::Dim));
    }
    let (value, source) = match it.kind == "locked" {
        true => (
            Cell::tone("locked", Tone::Dim),
            Cell::tone("locked", Tone::Dim),
        ),
        false => (
            Cell {
                ctl: Some(Ctl {
                    sole: true,
                    ..Ctl::new(VALUE_CTL, &it.key)
                }),
                ..Cell::tone(&it.value_str, level(&it.level))
            },
            Cell::tone(it.source_text.full(), source_tone(&it.source)),
        ),
    };
    let tip = if desc.is_empty() { &it.key } else { desc };
    let cells = vec![
        Cell {
            tip: Some(Shown::note_kept(tip)),
            more: pills,
            ..Cell::tone(it.label.full(), Tone::Head)
        },
        Cell::tone(r.section.full(), Tone::Dim),
        value,
        source,
        Cell::tone(&it.by, Tone::Dim),
        Cell::tone(&it.since, Tone::Dim),
        Cell::tone(&it.key, Tone::Dim),
    ];
    Row {
        key: Some(it.key.clone()),
        ..Row::of(cells)
    }
}

/// The note under each key that carries one (a stale override, an unreadable value).
fn notes<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<Part> {
    items
        .into_iter()
        .filter(|i| !i.note.is_empty())
        .map(|i| {
            let tone = level(&i.level);
            Part::Tiles {
                tiles: vec![Tile::figure(&i.key, &i.level, tone).noted(i.note.full())],
            }
        })
        .collect()
}

/// The key table and its notes: Fleet's under its view (headed with how many it keeps), or a Flow
/// panel's fixed list.
pub fn keys(rows: &[&SettingRow], view: Option<Summary>) -> Vec<Part> {
    let cols = vec![
        Col::new("setting", "setting", false, 0).flex(16),
        Col::new("section", "section", false, 3).capped(22),
        Col::new("value", "value", false, 1).capped(24).named(),
        Col::new("source", "source", false, 2).capped(28).pill(),
        Col::new("by", "by", false, 6).named(),
        Col::new("since", "since", false, 5).named(),
        Col::new("key", "key", false, 4).capped(44),
    ];
    let head = view.as_ref().map(|v| Head {
        count: Some(format!("{} of {}", rows.len(), v.total)),
        ..Head::new("Keys", Tone::Plain, None)
    });
    let (pre, hint) = match view {
        Some(_) => (FLEET_PRE, "search, or section:Runners"),
        None => ("", ""),
    };
    let mut parts = vec![Part::table(Table {
        pre,
        id: FLEET_ID,
        hint,
        head,
        view,
        cols,
        rows: rows.iter().map(|r| row(r)).collect(),
        empty: Some(Shown::note_kept("No setting is in the registry.")),
        ..Table::default()
    })];
    parts.extend(notes(rows.iter().map(|r| &r.item)));
    parts
}

/// Fleet: the tally, then every key it draws (`rows`, cut to `view`), or why the registry was not read.
pub fn fleet(page: &Page, rows: &[&SettingRow], view: Option<Summary>) -> Section {
    let parts = match &page.error {
        Some(why) => vec![Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Read", crate::reading::NOT_READ, Tone::Bad)
                    .noted(why.full()),
            ],
        }],
        None => {
            let mut parts = vec![tally(&page.tally)];
            parts.extend(keys(rows, view));
            parts.push(Part::Keys { keys: WHERE_SET });
            parts
        }
    };
    Section {
        id: "fleet",
        head: None,
        parts,
    }
}

/// The machine mode, its pick before it, and what the clock wants when it was set by hand.
fn mode(l: &Live) -> Vec<Part> {
    let m = &l.mode;
    if let Some(e) = &m.error {
        return vec![Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Read", crate::reading::NOT_READ, Tone::Bad)
                    .noted(&format!("Machine mode: {}", e.full())),
            ],
        }];
    }
    let by = if m.by == "hand" {
        "set by hand"
    } else {
        "by the clock"
    };
    let now = Cell {
        more: vec![Run::new(&format!("{} load, {by}", m.level), Tone::Dim)],
        ctl: Some(Ctl {
            lead: true,
            ..Ctl::new(MODE_CTL, "")
        }),
        ..Cell::tone(&m.mode, Tone::warn_if(m.off_clock, Tone::Plain))
    };
    let mut parts = vec![Part::table(Table {
        id: "set-switches",
        cols: vec![
            Col::new("switch", "switch", false, 0).lead(),
            Col::new("now", "in force", false, 0).flex(20),
        ],
        rows: vec![Row::of(vec![Cell::tone("Machine mode", Tone::Head), now])],
        ..Table::default()
    })];
    if m.off_clock {
        parts.push(Part::Tiles {
            tiles: vec![
                Tile::figure("Machine mode", &m.mode, Tone::Warn).noted(&format!(
                    "Set by hand: the clock wants {} in the {} ({}). Auto gives it back.",
                    m.clock_mode, m.part, m.window
                )),
            ],
        });
    }
    parts
}

/// One hold: its reason, with the Release the web draws under it, or who releases it.
fn hold(h: &HoldRow) -> Row {
    let mut why = Cell::tone(h.reason.full(), level(h.level));
    match h.can_release {
        true => why.ctl = Some(Ctl::new(RELEASE_CTL, &h.resource)),
        false => why.more = vec![Run::new("its holder releases it", Tone::Dim)],
    }
    Row::of(vec![
        Cell::tone(&h.resource, Tone::Head),
        Cell::tone(&h.kind, Tone::Dim),
        Cell::tone(&h.by, Tone::Dim),
        Cell::new(&h.since),
        Cell::new(&h.until),
        why,
    ])
}

fn holds(l: &Live, rows: &[&HoldRow], view: Option<Summary>) -> Section {
    let h = &l.holds;
    let total = view.as_ref().map_or(rows.len(), |v| v.total);
    let (tone, count) = match h.error {
        Some(_) => (Tone::Bad, None),
        None => (Tone::Plain, Some(total.to_string())),
    };
    let parts = match &h.error {
        Some(e) => vec![Part::Tiles {
            tiles: vec![
                crate::view::Tile::figure("Read", crate::reading::NOT_READ, Tone::Bad)
                    .noted(&format!("Holds: {}", e.full())),
            ],
        }],
        None => vec![
            Part::Ctl(Ctl::new(HOLD_CTL, "")),
            Part::table(Table {
                pre: HOLDS_PRE,
                id: HOLDS_ID,
                hint: "search, or kind:claim",
                cols: vec![
                    Col::new("resource", "resource", false, 0),
                    Col::new("kind", "kind", false, 3),
                    Col::new("by", "by", false, 4),
                    Col::new("since", "since", false, 5),
                    Col::new("until", "until", false, 2).named(),
                    Col::new("why", "why", false, 0).flex(16),
                ],
                rows: rows.iter().map(|r| hold(r)).collect(),
                empty: Some(Shown::note_kept("Nothing is held.")),
                view,
                ..Table::default()
            }),
            Part::Keys {
                keys: WHERE_SWITCHED,
            },
        ],
    };
    Section {
        id: "settings-holds",
        head: Some(Head {
            count,
            ..Head::new("Holds", tone, None)
        }),
        parts,
    }
}

/// Switches: the machine mode (and the web's lease Renew), the line to Flow where each stage's
/// switch and hold is, naming the stages held, then the holds (`rows`, cut to `view`).
pub fn switches(l: &Live, rows: &[&HoldRow], view: Option<Summary>) -> Vec<Section> {
    let bad = l.mode.error.is_some() || l.holds.error.is_some();
    let warn = l.mode.off_clock || l.holds.rows.iter().any(|r| r.level == "warn");
    let tone = if bad {
        Tone::Bad
    } else {
        Tone::warn_if(warn, Tone::Plain)
    };
    let mut top = mode(l);
    top.push(Part::Ctl(Ctl::new(LEASE_CTL, "")));
    let mut stages = vec![
        Run::new(
            "Each stage's switch and hold is on its connector on the",
            Tone::Dim,
        ),
        Run::link("Flow tab.", Link::tab("flow").href()),
    ];
    if !l.holds.on_flow.is_empty() {
        stages.push(Run::new(
            &format!("Held now: {}.", l.holds.on_flow.join(", ")),
            Tone::Plain,
        ));
    }
    vec![
        Section {
            id: "settings-switches",
            head: Some(Head::new("Switches", tone, None)),
            parts: top,
        },
        Section {
            id: "settings-stages",
            head: Some(Head::new("Stages", Tone::Plain, None)),
            parts: vec![Part::Line { runs: stages }],
        },
        holds(l, rows, view),
    ]
}

#[cfg(test)]
mod tests;
