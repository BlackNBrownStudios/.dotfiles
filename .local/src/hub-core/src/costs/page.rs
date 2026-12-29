//! The Costs page described once (`view`): every section of a `Board` as the lines, tiles,
//! switches, tables and charts both hubs draw, in `layout.rs`'s order. A word, a figure or a column
//! of Costs is written here; hub-tui's `pagedraw.rs` and agent-web's `page.js` only draw it.

use agent_core::fmt::{dur_secs, tokens, usd_est, usd_opt};

use super::{Board, Line as CostLine};
use crate::display::Shown;
use crate::links::{Kind as LinkKind, Link};
use crate::table::{Dir, Row as _, Summary, Val};
use crate::view::{
    clock, Bar, Cell, Chart, Col, Fold, Go, Head, How, Kind, Meter, Opt, Part, Row, Run, Section,
    Seg, Swatch, Switch, Table, Tile, Tone,
};

/// The view keys the page reads past the board's own: the tokens section's window (`tw=day`) and
/// the tool rows opened (`tok`, each a path like `Bash` or `Other/Edit`).
#[derive(Debug, Default, Clone)]
pub struct Opts {
    pub tok_day: bool,
    pub tok_open: Vec<String>,
}

/// The chart hues, by slot; a row past them, or an Other row, takes `OTHER`.
const SLOTS: [&str; 4] = ["c1", "c2", "c3", "c4"];
const OTHER: &str = "c-other";

/// Why What Langfuse sees is empty when the snapshot names no reason.
const NO_LANGFUSE: &str =
    "the snapshot has no langfuse section: written before the reader, or the run stopped";

/// Every section of Costs in the layout's order; one with nothing to show is left out.
pub fn page(b: &Board, o: &Opts) -> Vec<Section> {
    let tab = crate::layout::resolve("costs").map_or(&[][..], |t| t.sections);
    tab.iter()
        .filter_map(|id| {
            let parts_head = match *id {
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
                _ => None,
            };
            parts_head.map(|(head, parts)| Section { id, head, parts })
        })
        .collect()
}

type Built = (Option<Head>, Vec<Part>);

fn head(name: &str, tone: Tone, says: Option<&str>, fold: Option<Fold>) -> Option<Head> {
    Some(Head {
        name: Shown::title(name),
        count: None,
        tone,
        says: says.filter(|s| !s.is_empty()).map(Shown::note_kept),
        fold,
    })
}

fn counted(mut h: Option<Head>, t: &Summary) -> Option<Head> {
    if let Some(h) = h.as_mut() {
        h.count = Some(if t.shown == t.total {
            t.total.to_string()
        } else {
            format!("{} of {}", t.shown, t.total)
        });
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
            let at = order
                .iter()
                .position(|o| o == k)
                .unwrap_or(order.len() + i);
            let drop = if i == 0 { 0 } else { (at + 1).min(250) as u8 };
            col(k, h, num(i), drop)
        })
        .collect()
}

fn warn_lines(v: &[Shown]) -> Vec<Part> {
    v.iter().map(|e| Part::line(e.full(), Tone::Warn)).collect()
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

fn pct(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{:.1}%", v * 100.0))
}

/// The 24h fleet figure, the window tiles and direct Lazer use, then what each source says.
fn totals(b: &Board) -> Vec<Part> {
    let f = &b.fleet_cost;
    let warn = |t: String| vec![Run::new(&t, Tone::Warn)];
    let fleet = match &f.why {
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
    let mut tiles = vec![Tile {
        label: Shown::name(crate::vocab::tile("fleet_24h")),
        value: Shown::name(&fleet.0),
        hue: "c2",
        sub: fleet.1,
    }];
    for t in &b.totals {
        let (value, sub) = if t.days == 0 {
            (
                "-".to_string(),
                warn(format!("no nightly day in {}", t.window)),
            )
        } else {
            (usd_opt(Some(t.usd)), vec![])
        };
        tiles.push(Tile {
            label: Shown::name(&format!("{} {}", crate::vocab::tile("spend"), t.window)),
            value: Shown::name(&value),
            hue: if t.window == b.window { "c1" } else { OTHER },
            sub,
        });
    }
    let d = &b.direct;
    tiles.push(Tile {
        label: Shown::name(crate::vocab::tile("lazer_direct")),
        value: Shown::name(&usd_opt(Some(d.usd))),
        hue: "c3",
        sub: if d.unpriced > 0 {
            warn(format!("+{} unpriced", d.unpriced))
        } else {
            vec![]
        },
    });
    let mut asof = vec![Run::new("as of:", Tone::Dim)];
    for s in &b.sources {
        let when = s
            .as_of
            .map_or(crate::reading::NO_DATA.into(), |t| clock(t, b.at));
        asof.push(Run::new(
            &format!("{} {when}", s.name),
            Tone::warn_if(s.stale, Tone::Dim),
        ));
    }
    if let Some(g) = &b.grafana {
        asof.push(Run::link("trends in Grafana", g.clone()));
    }
    let mut out = vec![Part::Tiles { tiles }, Part::Line { runs: asof }];
    out.extend(warn_lines(&b.errors));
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
    let mut out = vec![];
    if !d.outside.is_empty() {
        out.push(Part::line(d.outside.full(), Tone::Dim));
    }
    if d.has_live {
        let mut opts = vec![opt("", "last 24h", d.live)];
        if !d.live {
            opts.push(opt(&d.day, &d.day, true));
        }
        out.push(Part::Switch(Switch {
            label: "day",
            key: "day",
            opts,
            hotkey: ", .",
        }));
    }
    let opts = d.cuts.iter().map(|c| opt(c, c, *c == d.cut_id)).collect();
    out.push(Part::Switch(Switch {
        label: "group",
        key: "g",
        opts,
        hotkey: "g",
    }));
    out.push(Part::Keys {
        keys: "v row, V opens a group",
    });
    if d.total.is_none() {
        out.push(Part::line("no session on this day", Tone::Dim));
        return (h, out);
    }
    let grp_cols = vec![
        col("name", "name", false, 0),
        col("sessions", "sessions", true, 3),
        col("cost", "cost", true, 1),
        col("share", "of day", true, 2),
        col("per_session", "$/session", true, 4),
        col("est", "est.", true, 5),
    ];
    let tot = |t: &crate::spend_history::Tot| {
        Row::plain([
            t.cut_value.clone(),
            t.sessions.to_string(),
            usd_est(t.cost),
            pct_text(t.share),
            usd_est(t.per_session),
            pct_text(t.est),
        ])
    };
    let total = d.total.as_ref().map(|t| tot(t).kind(Kind::Total));
    let Some(st) = &d.table else {
        let mut rows: Vec<Row> = total.into_iter().collect();
        rows.extend(d.groups.iter().map(|g| Row {
            go: Some(set("gv", &g.cut_value)),
            ..tot(g)
        }));
        out.push(Part::table(Table {
            pre: "gr",
            id: "costs-grp",
            hint: "search, or a name",
            view: d.group_table.clone(),
            cols: grp_cols,
            rows,
            empty: Some(Shown::note_kept("no group")),
            more: None,
        }));
        return (h, out);
    };
    // The total row stays on top of the sessions, the opened group's row under it.
    let mut rows = vec![];
    if let Some(t) = total {
        let back = (!d.cut_value.is_empty()).then(|| set("gv", ""));
        rows.push(Row { go: back, ..t });
    }
    rows.extend(d.open.iter().map(|o| tot(o).kind(Kind::Sel)));
    out.push(Part::table(Table {
        id: "spend-groups",
        cols: grp_cols,
        rows,
        ..Table::default()
    }));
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
    out.push(Part::table(Table {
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
        empty: None,
        more: (d.more > 0).then(|| Shown::note_kept(&format!("+{} more sessions", d.more))),
    }));
    if let Some(s) = &d.series {
        out.push(Part::Chart(Chart {
            id: "spend-series",
            go: "day",
            seek: None,
            name: Shown::note_kept(&format!("{}  {} in 30 days", s.session, s.total)),
            height: 80,
            sel: d.day.clone(),
            every: 7,
            bars: bars(&s.bars),
            legend: vec![],
        }));
    }
    let f = &b.fleet_cost;
    if f.why.is_none() && d.live {
        out.push(Part::line(f.coverage.full(), Tone::Dim));
        out.extend(warn_lines(&f.unpriced));
    }
    (h, out)
}

fn opt(pick: &str, name: &str, on: bool) -> Opt {
    Opt {
        pick: pick.into(),
        name: Shown::name(name),
        on,
    }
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
        out.push(Part::line("stale: no snapshot for yesterday", Tone::Warn));
    }
    if !h.last_day.is_empty() {
        out.push(Part::labelled("Last day ", &h.last_day, Tone::Plain));
    }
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
        id: "spend-days",
        go: "day",
        seek: Some("sessions"),
        name: Shown::note_kept("$/day, last 30 days"),
        height: 160,
        sel: b.day.day.clone(),
        every: 7,
        bars: bars(&h.chart),
        legend,
    }));
    out.push(Part::Keys {
        keys: ", and . pick a day   v opens a session",
    });
    if !h.months.is_empty() {
        out.push(Part::Chart(Chart {
            id: "spend-months",
            go: "",
            seek: None,
            name: Shown::note_kept("By month"),
            height: 160,
            sel: String::new(),
            every: 1,
            bars: bars(&h.months),
            legend: vec![],
        }));
    }
    let rows = h
        .rows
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
        .collect();
    let mut inner = vec![Part::table(Table {
        pre: "h",
        id: "costs-per",
        hint: "search, or a month: 2026-11",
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
        let t = format!(
            "{} days in the range have no figure and are not counted",
            h.missing
        );
        inner.push(Part::line(&t, Tone::Warn));
    }
    if !h.note.is_empty() {
        inner.push(Part::line(h.note.full(), Tone::Dim));
    }
    out.push(Part::Fold {
        fold: Fold::keyed("spend-periods", 'y'),
        name: Shown::title("Year, month and day rows"),
        parts: inner,
    });
    (hd, out)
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
        let opts = all.iter().map(|x| opt(x, x, *x == on)).collect();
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
    let cols = b
        .columns
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let at = ORDER.iter().position(|o| o == k).unwrap_or(ORDER.len());
            let c = col(
                k,
                header(k),
                NUM.contains(k),
                if i == 0 { 0 } else { at as u8 + 1 },
            );
            CAPS.iter()
                .find(|(n, _)| n == k)
                .map_or(c, |(_, n)| c.capped(*n))
        })
        .collect();
    let rows = b
        .rows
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
        .collect();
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
        more: None,
    }));
    if let Some(u) = b.unpriced {
        out.push(Part::line(u, Tone::Warn));
    }
    let sum = if b.unpriced.is_some() {
        "-".to_string()
    } else if matches!(b.by.as_str(), "tool" | "skill") {
        format!("{}, allocated, not metered", usd_opt(Some(b.shown_usd)))
    } else {
        usd_opt(Some(b.shown_usd))
    };
    let mut says = format!(
        "{} of {} rows, {sum}; rows: {}",
        b.table.shown, b.table.total, b.source
    );
    if matches!(b.by.as_str(), "model" | "harness") {
        let d = b.eval_days.map_or(String::new(), |d| format!(" over {d}d"));
        says += &format!(
            "; landed, redo, rev and $/PR are fleet-bench models{d}, per family, queue items only"
        );
    }
    out.push(Part::line(&says, Tone::Dim));
    out.push(Part::Keys {
        keys: "/ searches, s sorts, S flips, x clears, o opens the Grafana trends",
    });
    out
}

/// A Notes fold: what a block's figures cannot say.
fn notes(key: &'static str, counts: &str, notes: &[Shown]) -> Part {
    let mut parts = vec![Part::line(counts, Tone::Dim)];
    parts.extend(notes.iter().map(|n| Part::line(n.full(), Tone::Dim)));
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
        Part::line(&format!("window last {}d", s.days), Tone::Dim),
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

/// Who pays: the level on the head, the drip, when each source is back on pace, a row per source.
fn burn(b: &Board) -> Built {
    let u = &b.burn;
    let fold = Some(Fold {
        key: "burn",
        hotkey: None,
        phone_shut: true,
    });
    if u.accounts.is_empty() {
        return (
            head("Burn", Tone::Dim, Some(u.no_data.full()), fold),
            vec![],
        );
    }
    let h = head("Burn", Tone::of(&u.level), Some(u.head.full()), fold);
    let time = |t: i64| clock(t, u.at);
    let mut drip = vec![
        Run::new("Drip ", Tone::Dim),
        Run::new(u.drip_line.full(), Tone::Plain),
    ];
    if u.drip.held.is_some() {
        drip.push(Run {
            tone: Tone::Warn,
            ..Run::link(
                &format!("   dispatch held -> {}", crate::burn::hold_badge()),
                Link::tab("sessions").href(),
            )
        });
    }
    let mut out = vec![
        Part::Line { runs: drip },
        Part::labelled("Back on pace ", &u.pace_text(&time), Tone::Plain),
    ];
    let top: Vec<_> = u.accounts.iter().filter(|a| !a.nested).collect();
    let pc = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{}%", v.floor()));
    let rate = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.2}"));
    let at = |v: Option<i64>| v.map_or("-".into(), time);
    let mut rows: Vec<Row> = top
        .iter()
        .filter(|a| a.state == "ok")
        .map(|a| {
            // A dollar budget has no pace line, so its pace cells say nothing.
            let paced = |s: String| if a.unpaced { "-".into() } else { s };
            let mark = a.gone.filter(|_| !a.unpaced).map(|g| g / 100.0);
            let bar = Cell {
                meter: Some(Meter {
                    frac: a.used.unwrap_or(0.0) / 100.0,
                    mark,
                    hue: None,
                }),
                ..Cell::new("")
            };
            let room = match &a.room {
                Some(r) => Cell::tone(r.text.text(), if r.ok { Tone::Ok } else { Tone::Bad }),
                None => Cell::tone("-", Tone::Dim),
            };
            Row::of(vec![
                Cell::tone(&a.account, Tone::Head),
                Cell::new(&a.kind),
                Cell::new(&a.live.to_string()),
                bar,
                Cell::new(a.used_text.text()),
                Cell::new(&pc(a.gone)),
                Cell::new(&pc(a.reserve)),
                room,
                Cell::tone(
                    &paced(rate(Some(a.burn))),
                    Tone::warn_if(a.is_over, Tone::Plain),
                ),
                Cell::new(&paced(rate(a.sustain))),
                Cell::new(&paced(a.on_pace(a.burn_at, u.at, &time))),
                Cell::new(&paced(a.on_pace(a.idle_at, u.at, &time))),
                Cell::new(&at(a.run_out)),
                Cell::new(&at(a.resets)),
                Cell::new(&pc(a.five_hour)),
                Cell::new(&at(a.five_hour_resets)),
                Cell::new(&usd_opt(a.cost_24h)),
            ])
        })
        .collect();
    // The total is the sum of every source, so it shows only under the whole list.
    let whole = u
        .table
        .as_ref()
        .is_none_or(|t| t.shown == t.total && t.pager.is_none());
    if let (Some(f), true) = (&u.total, whole) {
        let d = || Cell::new("-");
        rows.push(
            Row::of(vec![
                Cell::tone("total", Tone::Head),
                d(),
                Cell::new(&f.live.to_string()),
                Cell::new(""),
                d(),
                d(),
                d(),
                d(),
                Cell::tone(
                    &format!("{:.2}", f.burn),
                    Tone::warn_if(f.over, Tone::Plain),
                ),
                Cell::new(&format!("{:.2}", f.sustain)),
                d(),
                d(),
                Cell::new(&at(f.run_out)),
                d(),
                d(),
                d(),
                Cell::new(&usd_opt(f.cost_24h)),
            ])
            .kind(Kind::Total),
        );
    }
    out.push(Part::table(Table {
        pre: "a",
        id: "costs-burn",
        hint: "search, or kind:claude",
        view: u.table.clone(),
        cols: vec![
            col("source", "source", false, 0),
            col("kind", "kind", false, 3),
            col("live", "live", true, 6),
            col("bar", "bar", false, 10),
            col("used", "used", true, 2),
            col("gone", "gone", true, 11),
            col("reserve", "reserve", true, 12),
            col("room", "room", false, 1),
            col("burn", "burn/h", true, 4),
            col("keeps", "keeps/h", true, 5),
            col("at_burn", "at burn", false, 8),
            col("if_idle", "if idle", false, 9),
            col("runs_out", "runs out", false, 13),
            col("resets", "resets", false, 14),
            col("five_hour", "5h", true, 7),
            col("five_hour_resets", "5h resets", false, 15),
            col("cost_24h", "$24h", true, 16),
        ],
        rows,
        empty: Some(Shown::note_kept(u.no_data.full())),
        more: None,
    }));
    for a in top.iter().filter(|a| !a.note.is_empty()) {
        let tone = match a.note_level {
            crate::vocab::Level::Bad => Tone::Bad,
            crate::vocab::Level::Warn => Tone::Warn,
            crate::vocab::Level::Neutral => Tone::Dim,
            crate::vocab::Level::Ok => Tone::Plain,
        };
        out.push(Part::Line {
            runs: vec![
                Run::new(&a.account, Tone::Head),
                Run::new(a.note.full(), tone),
            ],
        });
    }
    // The keys inside a pool are Consumers rows, so Burn only points there.
    if let Some(k) = &u.keys {
        out.push(Part::Line {
            runs: vec![
                Run::new("Keys ", Tone::Dim),
                Run::new(
                    k.head.full(),
                    if k.level == "ok" {
                        Tone::Dim
                    } else {
                        Tone::Warn
                    },
                ),
                Run::link(
                    "rows in Consumers (K)",
                    Link::to(LinkKind::Section, "costs/consumers").href(),
                ),
            ],
        });
    }
    (h, out)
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
    let mut out = warn_lines(c.stale.as_slice());
    out.extend(warn_lines(&c.errors));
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
        more: None,
    }));
    out.extend(Part::lines(c.pools.iter().map(String::as_str), Tone::Dim));
    out.extend(Part::lines([c.routes.full()], Tone::Dim));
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
        pct(Some(t.week.carried_share))
    );
    let h = head(
        "Where the tokens go",
        Tone::warn_if(t.stale, Tone::Plain),
        Some(&says),
        Some(Fold::keyed("tokens", 'u')),
    );
    let mut out = vec![];
    if t.stale {
        out.push(Part::line(
            &format!("stale: newest snapshot {}", t.date),
            Tone::Warn,
        ));
    }
    out.push(Part::Switch(Switch {
        label: "window",
        key: "tw",
        opts: vec![
            opt("day", "yesterday", o.tok_day),
            opt("", "7d", !o.tok_day),
        ],
        hotkey: "U",
    }));
    let (s, label) = match (o.tok_day, t.stale) {
        (true, false) => (&t.day, "yesterday"),
        (true, true) => (&t.day, t.date.as_str()),
        (false, _) => (&t.week, "7d"),
    };
    let partial = match s.partial {
        0 => String::new(),
        n => format!(", {n} of {} partial", s.days),
    };
    let read = t.generated_at.map_or("-".into(), |g| clock(g, b.at));
    let line = format!(
        "{label}: {} context, {}/response, tool output {}  (snapshot {}, {read}{partial})",
        tokens(Some(s.context as f64)),
        tokens(Some(s.per_response as f64)),
        pct(Some(s.carried_share)),
        t.date.get(5..).unwrap_or(&t.date),
    );
    out.push(Part::line(&line, Tone::warn_if(s.partial > 0, Tone::Dim)));
    let mut rows = vec![];
    walk(&s.tools, &o.tok_open, 0, "", &mut rows);
    out.push(Part::table(Table {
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
        more: None,
    }));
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
            vec![Part::line(why, Tone::Warn)],
        ));
    };
    let lead = if t.stale {
        format!("stale {}: ", t.date)
    } else {
        String::new()
    };
    let says = format!(
        "{lead}tool errors {}, gateway errors {}, gateway cost {}",
        pct(f.tool_error_share),
        pct(f.gateway_error_share),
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
            more: None,
        }),
        Part::Fold {
            fold: Fold::web("langfuse-counts"),
            name: Shown::title("Errors by class, and the gateway"),
            parts: vec![Part::Line { runs: tool }, Part::line(&gateway, Tone::Dim)],
        },
        Part::line(
            &format!("snapshot {}", t.date.get(5..).unwrap_or(&t.date)),
            Tone::Dim,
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
        out.push(Part::line(&format!("stale, as of {as_of}"), Tone::Warn));
    }
    let tail = if u.stale {
        String::new()
    } else {
        format!(", as of {as_of}")
    };
    out.push(Part::line(
        &format!("month {}, caps {}{tail}", u.month, u.caps.full()),
        Tone::Dim,
    ));
    if !u.partial.is_empty() {
        out.push(Part::line(
            &format!("partial, not counted: {}", Shown::joined(&u.partial, ", ")),
            Tone::Warn,
        ));
    }
    if !u.needs.is_empty() {
        out.push(Part::line(
            &format!("Needs a look {}", u.needs.len()),
            Tone::Warn,
        ));
        out.extend(warn_lines(&u.needs));
    }
    let groups: Vec<String> = u
        .groups
        .iter()
        .map(|g| {
            format!(
                "{} {} so far, {} by month end",
                g.name.full(),
                g.spent.full(),
                g.month
            )
        })
        .collect();
    out.push(Part::labelled("By group ", &groups.join("; "), Tone::Plain));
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
        more: None,
    }));
    let shares: Vec<String> = u
        .by_project
        .iter()
        .map(|x| format!("{} {}", x.project, x.usd.full()))
        .collect();
    out.push(Part::labelled(
        "By project ",
        &shares.join(", "),
        Tone::Plain,
    ));
    let lanes: Vec<&str> = u.by_lane.iter().map(Shown::full).collect();
    out.push(Part::labelled("By lane ", &lanes.join(", "), Tone::Plain));
    (h, out)
}

/// The sort mark a table's view puts on its column, for a drawer that prints one.
pub fn sort_mark(v: &Summary) -> Option<(&str, bool)> {
    v.columns
        .iter()
        .find_map(|c| c.sort.map(|d| (c.key.as_ref(), d == Dir::Asc)))
}
