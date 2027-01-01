//! The Costs page described once (`view`): every section of a `Board` as the lines, tiles,
//! switches, tables and charts both hubs draw, in `layout.rs`'s order. A word, a figure or a column
//! of Costs is written here; hub-tui's `pagedraw.rs` and agent-web's `page.js` only draw it.

use agent_core::fmt::{dur_secs, tokens, usd_est, usd_opt};

use super::{Board, Line as CostLine};
use crate::display::Shown;
use crate::links::{Kind as LinkKind, Link};
use crate::table::{Row as _, Summary, Val};
use crate::view::{
    clock, Bar, Cell, Chart, Col, Fold, Go, Head, How, Kind, Meter, Opt, Part, Row, Run, Section,
    Seg, Swatch, Switch, Table, Tile, Tone, Unit, OTHER, SLOTS,
};

mod burn;
use burn::burn;

/// The view keys the page reads past the board's own: the tokens section's window (`tw=day`) and
/// the tool rows opened (`tok`, each a path like `Bash` or `Other/Edit`).
#[derive(Debug, Default, Clone)]
pub struct Opts {
    pub tok_day: bool,
    pub tok_open: Vec<String>,
}

/// Why What Langfuse sees is empty when the snapshot names no reason.
const NO_LANGFUSE: &str =
    "the snapshot has no langfuse section: written before the reader, or the run stopped";

/// Every section of Costs in the layout's order; one with nothing to show is left out.
pub fn page(b: &Board, o: &Opts) -> Vec<Section> {
    page_of(b, o, crate::layout::sections("costs"))
}

/// The named sections of Costs in the given order, so a hub showing one inner tab builds only its
/// sections.
pub fn page_of(b: &Board, o: &Opts, ids: &[&'static str]) -> Vec<Section> {
    ids.iter()
        .filter_map(|id| {
            build(b, o, id)
                .flatten()
                .map(|(head, parts)| Section { id, head, parts })
        })
        .collect()
}

/// One section by its layout id: `None` when Costs has no such section, `Some(None)` when the
/// section has nothing to show.
pub(super) fn build(b: &Board, o: &Opts, id: &str) -> Option<Option<Built>> {
    Some(match id {
        "totals" => Some((None, totals(b))),
        "sessions" => Some(sessions(b)),
        "spend" => Some(spend(b)),
        "table" => Some((None, table(b))),
        "sections" => sections(b),
        "burn" => Some(burn(b)),
        "consumers" => consumers(b),
        "cpu" => cpu(b),
        "tokens" => Some(tokens_section(b, o)),
        "langfuse" => langfuse(b),
        "budget" => Some(budget(b)),
        _ => return None,
    })
}

pub(super) type Built = (Option<Head>, Vec<Part>);

fn head(name: &str, tone: Tone, says: Option<&str>, fold: Option<Fold>) -> Option<Head> {
    Some(Head {
        fold,
        ..Head::new(name, tone, says)
    })
}

fn counted(mut h: Option<Head>, t: &Summary) -> Option<Head> {
    if let Some(h) = h.as_mut() {
        h.count = Some(t.count());
    }
    h
}

fn col(key: &'static str, name: &'static str, num: bool, drop: u8) -> Col {
    Col::new(key, name, num, drop)
}

/// Columns from parallel keys and headers: the first is the name and never drops; `num` says
/// which are figures; `order` is the drop order (the earlier stays longer), the rest drop last.
fn cols_of(
    keys: &[&'static str],
    heads: &[&'static str],
    num: impl Fn(usize) -> bool,
    order: &[&str],
) -> Vec<Col> {
    keys.iter()
        .zip(heads)
        .enumerate()
        .map(|(i, (k, h))| {
            let at = order.iter().position(|o| o == k).unwrap_or(order.len() + i);
            let drop = if i == 0 { 0 } else { (at + 1).min(250) as u8 };
            col(k, h, num(i), drop)
        })
        .collect()
}

/// A share as a whole percent; one that rounds to 0 but is not 0 reads "<1%", so a priced row
/// never looks free.
fn pct_text(v: f64) -> String {
    if v > 0.0 && v <= 0.5 {
        "<1%".into()
    } else {
        format!("{v:.0}%")
    }
}

fn pct_tenth(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{:.1}%", v * 100.0))
}

fn warn(t: String) -> Vec<Run> {
    vec![Run::new(&t, Tone::Warn)]
}

/// The fleet's 24h figure, or why there is none.
fn fleet_tile(b: &Board) -> Tile {
    let f = &b.fleet_cost;
    let (value, sub) = match &f.why {
        Some(why) => ("-".to_string(), warn(why.full().to_string())),
        None => {
            let as_of = f.as_of.map_or("-".into(), |t| clock(t, b.at));
            let sub = if f.stale {
                warn(format!("stale, as of {as_of}"))
            } else {
                vec![]
            };
            (format!("about {}", f.usd.full()), sub)
        }
    };
    Tile {
        label: Shown::name(crate::vocab::tile("fleet_24h")),
        value: Shown::name(&value),
        hue: "c2",
        sub,
        ..Tile::default()
    }
}

/// A row of tiles as a part.
fn tiles(tiles: Vec<Tile>) -> Part {
    Part::Tiles { tiles }
}

/// When each source last read, a stale one warned, and the Grafana link.
fn as_of(b: &Board) -> Part {
    let mut runs = vec![Run::new("as of:", Tone::Dim)];
    for s in &b.sources {
        let when = s
            .as_of
            .map_or(crate::reading::NO_DATA.into(), |t| clock(t, b.at));
        runs.push(Run::new(
            &format!("{} {when}", s.name),
            Tone::warn_if(s.stale, Tone::Dim),
        ));
    }
    if let Some(g) = &b.grafana {
        runs.push(Run::link("trends in Grafana", g.clone()));
    }
    Part::Line { runs }
}

/// What direct Lazer use cannot see, after the unpriced sessions it counts.
fn direct_sub(d: &super::Direct) -> Vec<Run> {
    let mut sub = vec![];
    if d.unpriced > 0 {
        sub.push(Run::new(&format!("+{} unpriced", d.unpriced), Tone::Warn));
    }
    sub.push(Run::new(d.note, Tone::Dim));
    sub
}

/// The 24h fleet figure, the window tiles and direct Lazer use, then what each source says.
fn totals(b: &Board) -> Vec<Part> {
    let mut tiles = vec![fleet_tile(b)];
    for t in &b.totals {
        let (value, sub) = if t.days == 0 {
            (
                "-".to_string(),
                warn(format!("no nightly day in {}", t.window)),
            )
        } else {
            let to = t.through.get(5..).unwrap_or(&t.through);
            let cover = format!("{}d to {to}", t.days);
            (usd_opt(Some(t.usd)), vec![Run::new(&cover, Tone::Dim)])
        };
        tiles.push(Tile {
            label: Shown::name(&format!("{} {}", crate::vocab::tile("spend"), t.window)),
            value: Shown::name(&value),
            hue: if t.window == b.window { "c1" } else { OTHER },
            sub,
            ..Tile::default()
        });
    }
    let d = &b.direct;
    tiles.push(Tile {
        label: Shown::name(crate::vocab::tile("lazer_direct")),
        value: Shown::name(&usd_opt(Some(d.usd))),
        hue: "c3",
        sub: direct_sub(d),
        ..Tile::default()
    });
    let mut out = vec![
        Part::Tiles { tiles },
        Part::line(b.totals_note, Tone::Plain),
        as_of(b),
    ];
    out.extend(
        b.errors
            .iter()
            .filter(|e| !e.is_empty())
            .map(|e| Part::Tiles {
                tiles: vec![Tile::figure("Read error", e.full(), Tone::Warn)],
            }),
    );
    out
}

/// The picked day's spend table: its groups, or its sessions under the opened group's row, then
/// the opened session's own days.
fn sessions(b: &Board) -> Built {
    let d = &b.day;
    let fold = Some(Fold::web("spend-table"));
    if let Some(why) = &d.why {
        return (
            head("Spend table", Tone::Dim, Some(why.full()), fold),
            vec![],
        );
    }
    let mut h = head("Spend table", Tone::Plain, Some(d.head.full()), fold);
    if let Some(t) = d.table.as_ref().or(d.group_table.as_ref()) {
        h = counted(h, t);
    }
    let mut out = day_keys(d);
    if d.total.is_none() {
        out.push(Part::line("No session on this day.", Tone::Plain));
        return (h, out);
    }
    let total = d.total.as_ref().map(|t| tot(t).kind(Kind::Total));
    let Some(st) = &d.table else {
        out.push(group_table(d, total));
        return (h, out);
    };
    out.push(open_groups(d, total));
    out.push(session_table(d, st));
    if let Some(s) = &d.series {
        out.push(Part::Chart(Chart {
            id: "spend-series".into(),
            go: "day",
            seek: None,
            name: Shown::note_kept(&format!("{}  {} in 30 days", s.session, s.total)),
            height: 80,
            sel: d.day.clone(),
            every: 7,
            bars: bars(&s.bars),
            legend: vec![],
            unit: Unit::Usd,
            phone: 0,
            numbers: None,
        }));
    }
    let f = &b.fleet_cost;
    if f.why.is_none() && d.live {
        out.push(Part::line(f.coverage.full(), Tone::Plain));
        out.extend(f.unpriced.iter().filter(|e| !e.is_empty()).map(|e| {
            tiles(vec![Tile::figure(
                "Unpriced sessions",
                e.full(),
                Tone::Warn,
            )])
        }));
    }
    (h, out)
}

/// The day's groups under its total row, each opening its sessions.
fn group_table(d: &crate::spend_history::DayView, total: Option<Row>) -> Part {
    let mut rows: Vec<Row> = total.into_iter().collect();
    rows.extend(d.groups.iter().map(|g| Row {
        go: Some(set("gv", &g.cut_value)),
        ..tot(g)
    }));
    Part::table(Table {
        pre: "gr",
        id: "costs-grp",
        hint: "search, or a name",
        view: d.group_table.clone(),
        cols: grp_cols(),
        rows,
        empty: Some(Shown::note_kept("no group")),
        ..Default::default()
    })
}

/// The total row on top of the sessions, back to the groups, the opened group's row under it.
fn open_groups(d: &crate::spend_history::DayView, total: Option<Row>) -> Part {
    let mut rows = vec![];
    if let Some(t) = total {
        let back = (!d.cut_value.is_empty()).then(|| set("gv", ""));
        rows.push(Row { go: back, ..t });
    }
    rows.extend(d.open.iter().map(|o| tot(o).kind(Kind::Sel)));
    Part::table(Table {
        id: "spend-groups",
        cols: grp_cols(),
        rows,
        ..Table::default()
    })
}

/// The picked day's outside note, its day and group switches and their keys.
fn day_keys(d: &crate::spend_history::DayView) -> Vec<Part> {
    let mut out = vec![];
    if !d.outside.is_empty() {
        out.push(Part::line(d.outside.full(), Tone::Plain));
    }
    if d.has_live {
        let mut opts = vec![Opt::new("", "last 24h", d.live)];
        if !d.live {
            opts.push(Opt::new(&d.day, &d.day, true));
        }
        out.push(Part::Switch(Switch {
            label: "day",
            key: "day",
            opts,
            hotkey: ", .",
        }));
    }
    let opts = d
        .cuts
        .iter()
        .map(|c| Opt::new(c, c, *c == d.cut_id))
        .collect();
    out.push(Part::Switch(Switch {
        label: "group",
        key: "g",
        opts,
        hotkey: "g",
    }));
    out.push(Part::Keys {
        keys: "v row, V opens a group",
    });
    out
}

fn grp_cols() -> Vec<Col> {
    vec![
        col("name", "name", false, 0),
        col("sessions", "sessions", true, 3),
        col("cost", "cost", true, 1),
        col("share", "of day", true, 2),
        col("per_session", "$/session", true, 4),
        col("est", "est.", true, 5),
    ]
}

/// A group's or the day's total row.
fn tot(t: &crate::spend_history::Tot) -> Row {
    Row::plain([
        t.cut_value.clone(),
        t.sessions.to_string(),
        usd_est(t.cost),
        pct_text(t.share),
        usd_est(t.per_session),
        pct_text(t.est),
    ])
}

/// The opened group's sessions, the one whose days are open marked.
fn session_table(d: &crate::spend_history::DayView, st: &Summary) -> Part {
    let opt_s = |s: &Option<String>| s.clone().unwrap_or_else(|| "-".into());
    let picked = d.series.as_ref().map(|s| s.sid.as_str());
    let rows = d
        .rows
        .iter()
        .map(|r| {
            let row = Row::plain([
                r.session.clone(),
                r.who.clone(),
                opt_s(&r.project),
                opt_s(&r.harness),
                usd_est(r.cost),
                pct_text(r.share),
                pct_text(r.est),
                r.days.to_string(),
            ]);
            let kind = if picked == Some(r.sid.as_str()) {
                Kind::Sel
            } else {
                Kind::Plain
            };
            Row {
                go: Some(Go {
                    key: "sid",
                    pick: r.sid.clone(),
                    how: How::Flip,
                }),
                ..row.kind(kind)
            }
        })
        .collect();
    Part::table(Table {
        pre: "d",
        id: "costs-day",
        hint: "",
        view: Some(st.clone()),
        cols: vec![
            col("session", "session", false, 0),
            col("who", "who", false, 3),
            col("project", "project", false, 4),
            col("harness", "harness", false, 5),
            col("cost", "cost", true, 1),
            col("share", "of day", true, 2),
            col("est", "est.", true, 6),
            col("days", "days", true, 7),
        ],
        rows,
        more: (d.more > 0).then(|| Shown::note_kept(&format!("+{} more sessions", d.more))),
        ..Default::default()
    })
}

fn set(key: &'static str, pick: &str) -> Go {
    Go {
        key,
        pick: pick.into(),
        how: How::Set,
    }
}

/// Chart bars from spend days: billed and estimated stacked, a day with no figure a gap.
fn bars(v: &[crate::spend_history::Bar]) -> Vec<Bar> {
    v.iter()
        .map(|b| Bar {
            key: b.key.clone(),
            bar_label: b.bar_label.clone(),
            tip: b.tip.clone(),
            none: b.usd.is_none(),
            segs: vec![
                Seg {
                    v: b.measured,
                    hue: "c1",
                },
                Seg {
                    v: b.estimated,
                    hue: OTHER,
                },
            ],
            tone: Tone::Plain,
        })
        .collect()
}

/// The fleet's $/day over 30 days, its months, and the year, month and day rows (folded).
fn spend(b: &Board) -> Built {
    let h = &b.history;
    let fold = Some(Fold::web("spend"));
    if let Some(why) = &h.why {
        return (head("Spend", Tone::Dim, Some(why.full()), fold), vec![]);
    }
    let hd = head(
        "Spend",
        Tone::warn_if(h.stale, Tone::Plain),
        Some(&h.month),
        fold,
    );
    let mut out = vec![];
    if h.stale {
        out.push(tiles(vec![Tile::figure(
            "Spend snapshot",
            "Stale",
            Tone::Warn,
        )
        .noted("No snapshot for yesterday.")]));
    }
    if !h.last_day.is_empty() {
        out.push(tiles(vec![Tile::figure(
            "Last day",
            &h.last_day,
            Tone::Plain,
        )]));
    }
    out.extend(spend_charts(b));
    out.push(periods(h));
    (hd, out)
}

/// The fleet's $/day over 30 days with its keys, and the months.
fn spend_charts(b: &Board) -> Vec<Part> {
    let h = &b.history;
    let mut out = vec![];
    let legend = vec![
        Swatch {
            name: Shown::name("billed"),
            hue: "c1",
        },
        Swatch {
            name: Shown::name("estimated from tokens"),
            hue: OTHER,
        },
    ];
    out.push(Part::Chart(Chart {
        id: "spend-days".into(),
        go: "day",
        seek: Some("sessions"),
        name: Shown::note_kept("$/day, last 30 days"),
        height: 160,
        sel: b.day.day.clone(),
        every: 7,
        bars: bars(&h.chart),
        legend,
        unit: Unit::Usd,
        phone: 0,
        numbers: None,
    }));
    out.push(Part::Keys {
        keys: ", and . pick a day   v opens a session",
    });
    if !h.months.is_empty() {
        out.push(Part::Chart(Chart {
            id: "spend-months".into(),
            go: "",
            seek: None,
            name: Shown::note_kept("By month"),
            height: 160,
            sel: String::new(),
            every: 1,
            bars: bars(&h.months),
            legend: vec![],
            unit: Unit::Usd,
            phone: 0,
            numbers: None,
        }));
    }
    out
}

/// One row per year, month and day, a day plain and a sum a total.
fn period_rows(h: &crate::spend_history::History) -> Vec<Row> {
    h.rows
        .iter()
        .map(|r| {
            let row = Row::plain([
                r.when.as_str(),
                &r.total,
                &r.days.to_string(),
                r.per_day.text(),
                r.per_session.text(),
                r.vs_prev.text(),
                r.est.text(),
                r.landed.text(),
                r.per_pr.text(),
                r.fleet.text(),
            ]);
            row.kind(if r.kind == "day" {
                Kind::Plain
            } else {
                Kind::Total
            })
        })
        .collect()
}

/// The year, month and day rows, folded under y.
fn periods(h: &crate::spend_history::History) -> Part {
    let rows = period_rows(h);
    let mut inner = vec![Part::table(Table {
        pre: "h",
        id: "costs-per",
        hint: "search, or a month: 2026-11",
        head: None,
        view: h.table.clone(),
        cols: vec![
            col("period", "period", false, 0),
            col("total", "total", true, 1),
            col("days", "days", true, 9),
            col("per_day", "$/day", true, 2),
            col("per_session", "$/session", true, 6),
            col("vs_prev", "vs prev", true, 7),
            col("est", "est.", true, 8),
            col("landed", "landed", true, 3),
            col("per_pr", "$/PR", true, 4),
            col("fleet", "fleet", true, 5),
        ],
        rows,
        empty: Some(Shown::note_kept("no period")),
        more: (h.older > 0).then(|| Shown::note_kept(&format!("+{} older days", h.older))),
    })];
    if h.missing > 0 {
        inner.push(tiles(vec![Tile::figure(
            "Days without figures",
            &h.missing.to_string(),
            Tone::Warn,
        )
        .noted("These days are not counted.")]));
    }
    if !h.note.is_empty() {
        inner.push(Part::line(h.note.full(), Tone::Plain));
    }
    Part::Fold {
        fold: Fold::keyed("spend-periods", 'y'),
        name: Shown::title("Year, month and day rows"),
        parts: inner,
    }
}

/// A main-table column's header words.
fn header(col: &str) -> &'static str {
    match col {
        "session" => "session",
        "tool" => "tool",
        "skill" => "skill",
        "kind" => "kind",
        "work" => "work",
        "project" => "project",
        "harness" => "harness",
        "model" => "model",
        "runner" => "runner",
        "sessions" => "sess",
        "calls" => "calls",
        "tokens" => "tokens",
        "cost" => "cost",
        "share" => "of table",
        "landed" => "landed",
        "redo" => "redo",
        "reverts" => "rev",
        "per_pr" => "$/PR",
        "src" => "src",
        _ => "",
    }
}

/// The order the main table keeps its columns as the width drops: the key column and its cost
/// never drop; the evaluation goes before the share.
const ORDER: [&str; 19] = [
    "session", "tool", "skill", "kind", "work", "project", "harness", "model", "runner", "cost",
    "landed", "per_pr", "sessions", "calls", "share", "tokens", "redo", "reverts", "src",
];
const NUM: [&str; 9] = [
    "sessions", "calls", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr",
];
const CAPS: [(&str, usize); 5] = [
    ("model", 22),
    ("project", 20),
    ("runner", 22),
    ("tool", 28),
    ("skill", 28),
];

/// One main-table cell as both hubs print it.
fn show(l: &CostLine, col: &str) -> String {
    match col {
        "cost" => usd_opt(Some(l.cost)),
        "per_pr" => usd_opt(l.per_pr),
        "tokens" => tokens(l.tokens),
        "share" => format!("{:.0}%", l.share * 100.0),
        "landed" => l.landed.map_or("-".into(), |x| format!("{x:.2}")),
        "session" => l
            .session
            .as_deref()
            .map_or("-".into(), |s| s.chars().take(8).collect()),
        c => match l.val(c) {
            Val::Text(t) if !t.is_empty() => t,
            Val::Num(n) => format!("{n}"),
            _ => "-".into(),
        },
    }
}

/// The window and cut switches, the table of the cut and what is under it.
fn table(b: &Board) -> Vec<Part> {
    let sw = |label, key, all: &[&'static str], on: &str, hotkey| {
        let opts = all.iter().map(|x| Opt::new(x, x, *x == on)).collect();
        Part::Switch(Switch {
            label,
            key,
            opts,
            hotkey,
        })
    };
    let mut out = vec![
        sw("window", "w", &b.windows, &b.window, "w"),
        sw("by", "by", b.cuts, &b.by, "b/B"),
    ];
    let (cols, rows) = (main_cols(b), main_rows(b));
    let empty = if b.table.total > 0 {
        "nothing matches the query (x clears)"
    } else {
        "nothing spent in this window"
    };
    out.push(Part::table(Table {
        pre: "",
        id: "costs",
        hint: "search, or harness:codex -model:opus project:dotfiles",
        view: Some(b.table.clone()),
        cols,
        rows,
        empty: Some(Shown::note_kept(empty)),
        ..Default::default()
    }));
    if let Some(u) = b.unpriced {
        out.push(tiles(vec![Tile::figure(
            "Pricing",
            "Incomplete",
            Tone::Warn,
        )
        .noted(u)]));
    }
    out.extend(table_says(b));
    out.push(Part::Keys {
        keys: "/ searches, s sorts, S flips, x clears, o opens the Grafana trends",
    });
    out
}

/// The main table's columns, each with the width it drops at and its cap.
fn main_cols(b: &Board) -> Vec<Col> {
    let heads: Vec<&'static str> = b.columns.iter().map(|k| header(k)).collect();
    cols_of(b.columns, &heads, |i| NUM.contains(&b.columns[i]), &ORDER)
        .into_iter()
        .map(|c| {
            CAPS.iter()
                .find(|(n, _)| *n == c.key)
                .map_or(c, |(_, n)| c.capped(*n))
        })
        .collect()
}

/// The main table's rows; an unpriced window's dollar cells read "-".
fn main_rows(b: &Board) -> Vec<Row> {
    b.rows
        .iter()
        .map(|l| {
            Row::of(
                b.columns
                    .iter()
                    .map(|c| {
                        let t = if b.unpriced.is_some() && matches!(*c, "cost" | "share") {
                            "-".to_string()
                        } else {
                            show(l, c)
                        };
                        let tone = Tone::warn_if(*c == "src" && t == "mixed", Tone::Plain);
                        let tip = (*c == "session").then(|| l.title.clone()).flatten();
                        Cell {
                            tip,
                            ..Cell::tone(&t, tone)
                        }
                    })
                    .collect(),
            )
        })
        .collect()
}

/// Rows shown and their sum as tiles, then a Notes fold with the source and evaluation columns.
fn table_says(b: &Board) -> [Part; 2] {
    let sum = if b.unpriced.is_some() {
        "-".to_string()
    } else if matches!(b.by.as_str(), "tool" | "skill") {
        format!("{}, allocated, not metered", usd_opt(Some(b.shown_usd)))
    } else {
        usd_opt(Some(b.shown_usd))
    };
    let mut more = vec![];
    if matches!(b.by.as_str(), "model" | "harness") {
        let d = b.eval_days.map_or(String::new(), |d| format!(" over {d}d"));
        more.push(Shown::note_kept(&format!(
            "landed, redo, rev and $/PR are fleet-bench models{d}, per family, queue items only"
        )));
    }
    [
        tiles(vec![
            Tile::figure(
                "Rows",
                &format!("{} of {}", b.table.shown, b.table.total),
                Tone::Plain,
            ),
            Tile::figure("Shown spend", &sum, Tone::Plain),
        ]),
        notes("costs-notes", &format!("rows: {}", b.source), &more),
    ]
}

/// A Notes fold: what a block's figures cannot say.
fn notes(key: &'static str, counts: &str, notes: &[Shown]) -> Part {
    let mut parts = vec![Part::line(counts, Tone::Plain)];
    parts.extend(notes.iter().map(|n| Part::line(n.full(), Tone::Plain)));
    Part::Fold {
        fold: Fold::web(key),
        name: Shown::title("Notes"),
        parts,
    }
}

/// What each section of the repo costs to build, All PRs on top.
fn sections(b: &Board) -> Option<Built> {
    let s = &b.sections;
    let t = s.table.as_ref()?;
    let h = counted(
        head(
            "Sections",
            Tone::Plain,
            Some(s.head.full()),
            Some(Fold::keyed("sections", 'e')),
        ),
        t,
    );
    let mut order = vec![
        "section",
        "gate_min_per_pr",
        "first_try",
        "prs",
        "reds_per_pr",
        "gate_h",
        "green_lost",
        "cost_per_pr",
        "work_min_per_pr",
        "tokens_per_pr",
    ];
    // The sorted column is never the one a narrow screen drops, so its mark always shows.
    if let Some(c) = t
        .columns
        .iter()
        .find(|c| c.sort.is_some())
        .filter(|c| c.key != "section")
    {
        order.retain(|k| *k != c.key);
        order.insert(
            1,
            s.columns
                .iter()
                .find(|k| **k == c.key)
                .copied()
                .unwrap_or("section"),
        );
    }
    let mut cols = cols_of(s.columns, &s.headers, |i| i > 0, &order);
    if let Some(c) = cols.first_mut() {
        c.cap = 40;
    }
    let mut rows = vec![Row::plain(&s.all_cells).kind(Kind::Total)];
    rows.extend(s.rows.iter().map(Row::plain));
    let parts = vec![
        Part::line(
            &format!("The window covers the last {} days.", s.days),
            Tone::Plain,
        ),
        Part::table(Table {
            pre: "s",
            id: "costs-sec",
            hint: "search, or section:agent-web",
            view: Some(t.clone()),
            cols,
            rows,
            ..Table::default()
        }),
        notes("sections-notes", crate::sections::COUNTS, &s.notes),
    ];
    Some((h, parts))
}

/// Who spends: one row per LLM consumer, a runner with a priority or a gateway key.
fn consumers(b: &Board) -> Option<Built> {
    let c = &b.consumers;
    let t = c.table.as_ref()?;
    let tone = if c.level == "ok" {
        Tone::Plain
    } else {
        Tone::of(c.level)
    };
    let h = counted(
        head(
            "Consumers",
            tone,
            Some(c.head.full()),
            Some(Fold::keyed("consumers", 'K')),
        ),
        t,
    );
    let mut out: Vec<Part> = c
        .stale
        .iter()
        .filter(|e| !e.is_empty())
        .map(|e| {
            tiles(vec![
                Tile::figure("Consumer snapshot", "Stale", Tone::Warn).noted(e.full())
            ])
        })
        .collect();
    out.extend(
        c.errors
            .iter()
            .filter(|e| !e.is_empty())
            .map(|e| tiles(vec![Tile::figure("Read error", e.full(), Tone::Warn)])),
    );
    let order = [
        "consumer", "status", "priority", "spent", "budget", "runs_on", "fallback",
    ];
    let caps = [
        ("consumer", 24),
        ("runs_on", 32),
        ("budget", 26),
        ("fallback", 24),
    ];
    let cols = cols_of(c.columns, &c.headers, |_| false, &order)
        .into_iter()
        .map(|x| {
            caps.iter()
                .find(|(k, _)| *k == x.key)
                .map_or(x, |(_, n)| x.capped(*n))
        })
        .collect();
    let rows = c
        .rows
        .iter()
        .map(|r| {
            let tone = if r.level == "bad" {
                Tone::Bad
            } else {
                Tone::Plain
            };
            Row::of(
                c.columns
                    .iter()
                    .map(|k| {
                        let t = if *k == "consumer" && r.level != "bad" {
                            Tone::Head
                        } else {
                            tone
                        };
                        Cell::tone(r.show(k), t)
                    })
                    .collect(),
            )
        })
        .collect();
    let empty = if t.total > 0 {
        "No consumer matches."
    } else {
        "No consumer configured."
    };
    out.push(Part::table(Table {
        pre: "c",
        id: "costs-cons",
        hint: "search, or priority:low -status:ok",
        view: Some(t.clone()),
        cols,
        rows,
        empty: Some(Shown::note_kept(empty)),
        ..Default::default()
    }));
    out.extend(Part::lines(c.pools.iter().map(String::as_str), Tone::Plain));
    out.extend(Part::lines([c.routes.full()], Tone::Plain));
    Some((h, out))
}

/// Each recorded queue-baseline run's cores per service.
fn cpu(b: &Board) -> Option<Built> {
    let c = &b.cpu;
    let t = c.table.as_ref()?;
    let h = counted(
        head(
            "Service CPU",
            Tone::Plain,
            Some(c.head.full()),
            Some(Fold::web("cpu")),
        ),
        t,
    );
    let order = [
        "unit", "cores", "change", "run", "at", "cpu_s", "wall_h", "runs",
    ];
    let mut cols = cols_of(c.columns, &c.headers, |i| i > 2, &order);
    if let Some(x) = cols.first_mut() {
        x.cap = 40;
    }
    let parts = vec![
        Part::table(Table {
            pre: "u",
            id: "costs-cpu",
            hint: "search, or unit:agent-web",
            view: Some(t.clone()),
            cols,
            rows: c.rows.iter().map(Row::plain).collect(),
            ..Table::default()
        }),
        notes("cpu-notes", crate::service_cpu::COUNTS, &c.notes),
    ];
    Some((h, parts))
}

/// A duration as the tool tables read it: 99ms, 17.5s.
fn ms(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

/// A tool row's key in an open path: an Other row is "Other", since its label counts the tools it
/// holds and that count differs between windows and snapshots.
pub fn part_key(r: &crate::tokens::Share) -> &str {
    if r.other {
        "Other"
    } else {
        &r.tool
    }
}

/// Where the tokens go: one window's tool rows, a row with parts opening to them.
fn tokens_section(b: &Board, o: &Opts) -> Built {
    let Some(t) = &b.tokens else {
        let dir = agent_core::paths::tilde(&crate::boards::token_usage_dir());
        let says = format!("no snapshot in {dir}");
        return (
            head("Where the tokens go", Tone::Warn, Some(&says), None),
            vec![],
        );
    };
    let says = format!(
        "7d {}, tool output {}",
        tokens(Some(t.week.context as f64)),
        pct_tenth(Some(t.week.carried_share))
    );
    let h = head(
        "Where the tokens go",
        Tone::warn_if(t.stale, Tone::Plain),
        Some(&says),
        Some(Fold::keyed("tokens", 'u')),
    );
    let mut out = vec![];
    if t.stale {
        out.push(tiles(vec![Tile::figure(
            "Token snapshot",
            "Stale",
            Tone::Warn,
        )
        .noted(&format!("Newest snapshot {}", t.date))]));
    }
    out.push(Part::Switch(Switch {
        label: "window",
        key: "tw",
        opts: vec![
            Opt::new("day", "yesterday", o.tok_day),
            Opt::new("", "7d", !o.tok_day),
        ],
        hotkey: "U",
    }));
    let s = if o.tok_day { &t.day } else { &t.week };
    out.push(window_line(b, t, o.tok_day));
    out.push(tool_table(s, &o.tok_open));
    out.push(Part::Keys {
        keys: "i opens the next tool's rows, U yesterday | 7d",
    });
    let cut = Link::to(LinkKind::CostBy, "tool").href() + "&w=7d";
    out.push(Part::Line {
        runs: vec![
            Run::new("dollars per tool: ", Tone::Dim),
            Run::link("the tool cut", cut),
        ],
    });
    (h, out)
}

/// The picked window's context, per-response size and tool-output share as tiles, with the snapshot.
fn window_line(b: &Board, t: &crate::tokens::Tokens, day: bool) -> Part {
    let (s, label) = match (day, t.stale) {
        (true, false) => (&t.day, "yesterday"),
        (true, true) => (&t.day, t.date.as_str()),
        (false, _) => (&t.week, "7d"),
    };
    let partial = match s.partial {
        0 => String::new(),
        n => format!(", {n} of {} partial", s.days),
    };
    let read = t.generated_at.map_or("-".into(), |g| clock(g, b.at));
    tiles(vec![
        Tile::figure("Context", &tokens(Some(s.context as f64)), Tone::Plain).noted(&format!(
            "{label}; snapshot {}, {read}{partial}",
            t.date.get(5..).unwrap_or(&t.date)
        )),
        Tile::figure(
            "Per response",
            &tokens(Some(s.per_response as f64)),
            Tone::Plain,
        ),
        Tile::figure(
            "Tool output",
            &pct_tenth(Some(s.carried_share)),
            Tone::warn_if(s.partial > 0, Tone::Plain),
        ),
    ])
}

/// One window's tool rows, a row with parts opening to them.
fn tool_table(s: &crate::tokens::Split, open: &[String]) -> Part {
    let mut rows = vec![];
    walk(&s.tools, open, 0, "", &mut rows);
    Part::table(Table {
        pre: "t",
        id: "costs-tok",
        hint: "search a tool or a command: sed",
        view: s.table.clone(),
        cols: vec![
            col("tool", "by tool", false, 0),
            col("calls", "calls", true, 5),
            col("output", "output", true, 2),
            col("share", "of output", true, 1),
            col("carried", "re-read", true, 4),
            col("time", "time", true, 3),
            col("avg", "avg", true, 6),
        ],
        rows,
        empty: Some(Shown::note_kept("no tool output in the window")),
        ..Default::default()
    })
}

/// The tool rows, a row with parts opening to every one of them under it when its path is open.
/// A top-level row keeps its colour by its slot, so a sort or a search never recolours it; parts
/// by their place.
fn walk(rs: &[crate::tokens::Share], open: &[String], depth: usize, pre: &str, out: &mut Vec<Row>) {
    for (i, r) in rs.iter().enumerate() {
        let path = format!("{pre}{}", part_key(r));
        let has = !r.parts.is_empty();
        let on = has && open.contains(&path);
        let slot = if depth > 0 { Some(i) } else { r.slot };
        let hue = slot
            .and_then(|s| SLOTS.get(s))
            .filter(|_| !r.other)
            .copied()
            .unwrap_or(OTHER);
        let time = match (r.timed, r.ms) {
            (0, _) => "-".into(),
            (_, 0..1000) => ms(r.ms),
            _ => dur_secs(r.ms as f64 / 1000.0),
        };
        let share = Cell {
            meter: Some(Meter {
                frac: r.share,
                mark: None,
                hue: Some(hue),
            }),
            ..Cell::new(&format!("{:.1}%", r.share * 100.0))
        };
        out.push(Row {
            cells: vec![
                Cell::new(&r.tool),
                Cell::new(&r.calls.to_string()),
                Cell::new(&format!("{} ch", tokens(Some(r.chars as f64)))),
                share,
                Cell::new(&tokens(Some(r.carried_tokens as f64))),
                Cell::new(&time),
                Cell::new(&r.ms.checked_div(r.timed).map_or("-".into(), ms)),
            ],
            kind: if on { Kind::Sel } else { Kind::Plain },
            go: has.then(|| Go {
                key: "tok",
                pick: path.clone(),
                how: How::Join,
            }),
            depth,
            opens: has.then_some(on),
            ..Row::default()
        });
        if on {
            walk(&r.parts, open, depth + 1, &format!("{path}/"), out);
        }
    }
}

/// What Langfuse sees: tool latency, tool errors by class, gateway errors and cost. The gateway's
/// dollars are its alone, never summed with the sessions'.
fn langfuse(b: &Board) -> Option<Built> {
    let t = b.tokens.as_ref()?;
    let fold = Some(Fold::keyed("langfuse", 'l'));
    let name = "What Langfuse sees";
    let Some(f) = &t.langfuse.figures else {
        let says = format!("no figures in snapshot {}", t.date);
        let why = t.langfuse.why.as_ref().map_or(NO_LANGFUSE, |w| w.full());
        return Some((
            head(name, Tone::Warn, Some(&says), fold),
            vec![tiles(vec![
                Tile::figure("Langfuse", "No data", Tone::Warn).noted(why)
            ])],
        ));
    };
    let lead = if t.stale {
        format!("stale {}: ", t.date)
    } else {
        String::new()
    };
    let says = format!(
        "{lead}tool errors {}, gateway errors {}, gateway cost {}",
        pct_tenth(f.tool_error_share),
        pct_tenth(f.gateway_error_share),
        usd_opt(Some(f.gateway_cost_usd))
    );
    let h = head(name, Tone::warn_if(t.stale, Tone::Plain), Some(&says), fold);
    let rows = f
        .tools
        .iter()
        .map(|x| {
            Row::plain([
                x.tool.clone(),
                x.calls.to_string(),
                ms(x.p50_ms),
                ms(x.p95_ms),
                dur_secs(x.total_s as f64),
            ])
        })
        .collect();
    let models = f
        .gateway_models
        .iter()
        .map(|m| format!("{} {}", m.model, usd_opt(Some(m.cost_usd))))
        .chain((f.gateway_other_models > 0).then(|| format!("{} more", f.gateway_other_models)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut tool = vec![Run::new(
        &format!(
            "tool errors: {} of {} executions ({})",
            f.tool_errors,
            f.tool_executions,
            f.tool_error_line.full()
        ),
        Tone::Dim,
    )];
    if f.truncated {
        tool.push(Run::new(
            "(classes partial: more errors than were paged)",
            Tone::Warn,
        ));
    }
    let gateway = format!(
        "gateway: {} calls, {} errors ({}), {} tokens; dearest: {}",
        f.gateway_calls,
        f.gateway_errors,
        f.gateway_error_line.full(),
        tokens(Some(f.gateway_tokens as f64)),
        if models.is_empty() { "none" } else { &models }
    );
    let out = vec![
        Part::table(Table {
            pre: "l",
            id: "costs-slow",
            hint: "search a tool",
            view: t.langfuse.table.clone(),
            cols: vec![
                col("tool", "slowest tools", false, 0),
                col("calls", "calls", true, 3),
                col("p50", "p50", true, 4),
                col("p95", "p95", true, 2),
                col("total", "total", true, 1),
            ],
            rows,
            empty: Some(Shown::note_kept("no tool timed")),
            ..Default::default()
        }),
        Part::Fold {
            fold: Fold::web("langfuse-counts"),
            name: Shown::title("Errors by class, and the gateway"),
            parts: vec![Part::Line { runs: tool }, Part::line(&gateway, Tone::Plain)],
        },
        Part::line(
            &format!("Snapshot {}.", t.date.get(5..).unwrap_or(&t.date)),
            Tone::Plain,
        ),
    ];
    Some((h, out))
}

/// This month's cash by bill, the one cash view on the page.
fn budget(b: &Board) -> Built {
    let u = &b.budget;
    let fold = Some(Fold::web("budget"));
    if let Some(why) = &u.why {
        return (head("Budget", Tone::Warn, Some(why.full()), fold), vec![]);
    }
    let warn = u.stale || !u.needs.is_empty() || !u.partial.is_empty();
    let says = format!(
        "{} so far, {} by month end",
        u.spent.full(),
        u.projected.full()
    );
    let h = head(
        "Budget",
        Tone::warn_if(warn, Tone::Plain),
        Some(&says),
        fold,
    );
    let as_of = u.as_of.map_or("-".into(), |t| clock(t, b.at));
    let mut out = vec![];
    if u.stale {
        out.push(tiles(vec![Tile::figure(
            "Budget snapshot",
            "Stale",
            Tone::Warn,
        )
        .noted(&format!("As of {as_of}"))]));
    }
    let tail = if u.stale {
        String::new()
    } else {
        format!(", as of {as_of}")
    };
    out.push(Part::line(
        &format!("Month {}, caps {}{tail}.", u.month, u.caps.full()),
        Tone::Plain,
    ));
    if !u.partial.is_empty() {
        out.push(tiles(vec![Tile::figure(
            "Budget coverage",
            "Partial",
            Tone::Warn,
        )
        .noted(&format!(
            "Not counted: {}",
            Shown::joined(&u.partial, ", ")
        ))]));
    }
    if !u.needs.is_empty() {
        out.push(tiles(vec![Tile::figure(
            "Needs a look",
            &u.needs.len().to_string(),
            Tone::Warn,
        )
        .noted(&Shown::joined(&u.needs, "; "))]));
    }
    let groups = u
        .groups
        .iter()
        .map(|g| {
            Tile::figure(g.name.full(), g.spent.full(), Tone::Plain)
                .noted(&format!("so far, {} by month end", g.month))
        })
        .collect();
    out.push(Part::line("By group", Tone::Plain));
    out.push(tiles(groups));
    let rows = u
        .rows
        .iter()
        .map(|x| {
            let t = Tone::warn_if(x.status != "ok", Tone::Plain);
            let note = Cell {
                tip: Some(x.note.clone()),
                ..Cell::tone(x.note.text(), Tone::Dim)
            };
            Row::of(vec![
                Cell::tone(&x.account, t),
                Cell::tone(x.group.text(), Tone::Dim),
                Cell::tone(&x.kind, Tone::Dim),
                Cell::new(x.cap.text()),
                Cell::tone(x.spent.text(), t),
                Cell::new(&x.month),
                note,
            ])
        })
        .collect();
    out.push(Part::table(Table {
        pre: "b",
        id: "costs-bill",
        hint: "search, or group:ci kind:metered",
        view: u.table.clone(),
        cols: vec![
            col("bill", "bill", false, 0),
            col("group", "group", false, 5),
            col("kind", "kind", false, 6),
            col("cap", "cap", true, 3),
            col("spent", "so far", true, 1),
            col("month", "month est.", true, 2),
            col("note", "note", false, 4),
        ],
        rows,
        empty: Some(Shown::note_kept("no bill read")),
        ..Default::default()
    }));
    let shares: Vec<Tile> = u
        .by_project
        .iter()
        .map(|x| Tile::figure(&x.project, x.usd.full(), Tone::Plain))
        .collect();
    if !shares.is_empty() {
        out.push(Part::line("By project", Tone::Plain));
        out.push(tiles(shares));
    }
    let lanes: Vec<&str> = u.by_lane.iter().map(Shown::full).collect();
    out.push(Part::line(
        &format!("By lane: {}.", lanes.join(", ")),
        Tone::Plain,
    ));
    (h, out)
}
