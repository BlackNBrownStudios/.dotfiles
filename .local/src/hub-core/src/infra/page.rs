//! Infra's Machines inner tab described once (`view`): the headline tiles, the Space table, the
//! machines table and the job kinds table, and Runners' waiting jobs, in `layout.rs`'s order. A
//! word, a figure or a column of these sections is written here; hub-tui's `pagedraw.rs` and
//! agent-web's `page.js` only draw it. A pool page's two tables are the same two (`pool_page_of`),
//! Providers is its own read's (`providers_section`), a machine page's lists are `machine`'s, the
//! CI runners section is `ci.rs`, and Local Unity is the jobs ledger's count as one tile.

use crate::machine_page::GIB;
use agent_core::fmt::{counted, dur_secs, pct};
use fleet_tools::text::dash;

use super::Infra;
use crate::ci::Queued;
use crate::display::Shown;
use crate::machines::{Machine, Pool};
use crate::reading::NO_DATA;
use crate::table::{Row as _, Summary, View};
use crate::view::{clock, Cell, Col, Head, Meter, Part, Row, Run, Section, Table, Tile, Tone};
use crate::vocab::Level;
use crate::workload::{HostSpace, Space};

/// The tab's tables and the prefix of each one's view keys in the URL (`mq`, `ms`, `msort`, `mdir`
/// for Machines). agent-web reads its keys under these and infra.js `INFRA_TABLES` is written from
/// them (assets.rs `generated`).
pub const TABLES: [(&str, &str); 6] = [
    ("space", "sp"),
    ("machines", "m"),
    ("pools", "p"),
    ("runners", "r"),
    ("queued", "w"),
    ("providers", "v"),
];

/// The view each table is drawn under: the terminal's own per table, the web's from the URL.
#[derive(Debug, Default, Clone)]
pub struct Opts {
    pub space: View,
    pub machines: View,
    pub pools: View,
    pub queued: View,
    pub runners: View,
    /// The CI runs that went red in the last day: the runs read's `Counts::recent_red`, none
    /// before that read lands (the CI head then says neither failed nor green).
    pub failed: Option<usize>,
}

mod ci;
pub use ci::{phone_tables, PODS};

/// The sections this module describes, by layout id: the rest of Infra is drawn by its own code
/// until its phase moves it here.
pub const SECTIONS: [&str; 5] = ["machines", "pools", "ci", "waiting", "local"];

/// The named sections of Infra this module describes, in the given order; an id it does not
/// describe is left out, so a hub passes its inner tab's sections as they are.
pub fn page_of(i: &Infra, o: &Opts, now: i64, ids: &[&'static str]) -> Vec<Section> {
    ids.iter()
        .filter_map(|id| {
            let (head, parts) = match *id {
                "machines" => (None, machines(i, o, now)),
                "pools" => (None, vec![Part::table(pools_table(&i.pools, &o.pools))]),
                "ci" => (Some(ci::ci_head(&i.ci, o.failed)), ci::parts(i, o)),
                "waiting" => (
                    None,
                    vec![Part::table(queued_table(
                        &i.ci.queue,
                        &o.queued,
                        "Waiting for a runner",
                    ))],
                ),
                "local" => (
                    None,
                    vec![Part::Tiles {
                        tiles: vec![local(i)],
                    }],
                ),
                _ => return None,
            };
            Some(Section { id, head, parts })
        })
        .collect()
}

/// Local Unity: the day's failed local gates as one tile named for them, linking to the Jobs view
/// of them (`jobs::unity_failed_line`, set by `infra::gather`); a ledger not read yet says so,
/// never 0.
fn local(i: &Infra) -> Tile {
    i.ci.local
        .clone()
        .unwrap_or_else(crate::jobs::unity_unread)
        .tile()
}

/// The element id of each table this module describes, by `TABLES` name: the web's bar routes its
/// events by it, and the terminal marks the table with the keys by it.
const IDS: [(&str, &str); 6] = [
    ("space", "infra-sp"),
    ("machines", "infra-m"),
    ("pools", "infra-p"),
    ("runners", "infra-r"),
    ("queued", "infra-w"),
    ("providers", "infra-v"),
];

/// Table `name`'s element id (`IDS`); none for a table this module does not describe yet.
pub fn table_id(name: &str) -> Option<&'static str> {
    IDS.iter().find(|(n, _)| *n == name).map(|(_, id)| *id)
}

/// The view-key prefix of table `name` (`TABLES`).
pub fn pre(name: &str) -> &'static str {
    TABLES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or("", |(_, p)| p)
}

/// Row `i`'s link in column `key` (`Summary::links`, empty when no row links anything).
fn link(t: &Summary, i: usize, key: &str) -> Option<String> {
    t.links.get(i).and_then(|l| l.get(key)).cloned()
}

/// A table's head: its name, how many rows it shows of how many, and its tone and line.
fn head(name: &str, t: &Summary, tone: Tone, says: Option<&str>) -> Option<Head> {
    Some(Head {
        count: Some(t.count()),
        ..Head::new(name, tone, says)
    })
}

/// The tile colour of a KPI's verdict (ui.js `KPI_TONE`); a count with no verdict is blue.
fn kpi_hue(l: Option<crate::home::Level>) -> &'static str {
    match l.map(Level::from) {
        None => "b-working",
        Some(Level::Ok) => "b-done",
        Some(Level::Warn) => "b-stalled",
        Some(Level::Bad) => "b-needs",
        Some(Level::Neutral) => "c-other",
    }
}

/// The Machines section: the headline tiles (`Infra::kpis`), Space, the machines, and the line
/// that says what waits for a runner.
fn machines(i: &Infra, o: &Opts, now: i64) -> Vec<Part> {
    let tiles = i
        .kpis
        .iter()
        .map(|k| Tile {
            label: Shown::note_kept(k.name),
            value: k.value.clone(),
            hue: kpi_hue(k.level),
            sub: (!k.sub.is_empty())
                .then(|| Run::new(k.sub.full(), Tone::Dim))
                .into_iter()
                .collect(),
            ..Tile::default()
        })
        .collect();
    let mut parts = vec![Part::Tiles { tiles }];
    parts.extend(space(&i.space, &o.space));
    parts.push(Part::table(machines_table(
        &i.machines,
        &o.machines,
        now,
        Some("Machines"),
    )));
    if let Some(l) = &i.ci.glance.pending_line {
        parts.push(Part::Tiles {
            tiles: vec![Tile::figure("Pending jobs", l.full(), Tone::Warn)],
        });
    }
    parts
}

/// Space (`workload::Space`): one row per machine that reports its cores, split by owner class,
/// headed by the cluster's figures and other's share (amber past `workload::OTHER_HIGH`), its
/// notes under it.
fn space(sp: &Space, v: &View) -> Vec<Part> {
    let rows = sp.rows();
    let (shown, t) = v.summary(&rows);
    let says = [sp.head.full(), sp.other_line.full()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let cols = space_cols(sp);
    let rows = space_rows(sp, &shown, &t, &cols);
    let mut parts = vec![Part::table(Table {
        pre: pre("space"),
        id: table_id("space").unwrap_or_default(),
        hint: "search, or state:runaway",
        head: head(
            "Space",
            &t,
            Tone::warn_if(sp.other_warn, Tone::Plain),
            Some(&says),
        ),
        cols,
        rows,
        empty: Some(Shown::note_kept("No machine reports its cores.")),
        view: Some(t),
        ..Table::default()
    })];
    parts.extend(Part::lines(
        [&sp.notes, &sp.no_split_note, &sp.no_owner_note].map(Shown::full),
        Tone::Plain,
    ));
    parts
}

/// Space's columns: the classes the series name and the fixed ones, in the order narrowing drops
/// them. A class slot no class fills has no label, so it is not a column.
fn space_cols(sp: &Space) -> Vec<Col> {
    let mut cols: Vec<Col> = HostSpace::COLUMNS
        .iter()
        .filter_map(|k| {
            let name = *sp.labels.get(*k)?;
            let num = !matches!(*k, "machine" | "state" | "runaway");
            let drop = match *k {
                "machine" => 0,
                "state" => 13,
                "free" => 1,
                "runaway" => 2,
                "mem" => 3,
                "other" => 4,
                "cores" => 14,
                "disk" => 15,
                _ => 5,
            };
            let col = Col::new(k, name, num, drop);
            // Free is a bare count of cores, so a phone card words it.
            Some(if *k == "free" { col.named() } else { col })
        })
        .collect();
    for c in cols.iter_mut() {
        c.cap = match c.key {
            "machine" => 20,
            "runaway" => 22,
            _ => 0,
        };
    }
    cols
}

/// Space's rows, a hot cell amber and other's cell saying what it holds on hover.
fn space_rows(sp: &Space, shown: &[&&HostSpace], t: &Summary, cols: &[Col]) -> Vec<Row> {
    let other_tip = sp
        .columns
        .iter()
        .find(|c| c.key == "other")
        .map(|c| c.note.clone())
        .filter(|n| !n.is_empty());
    shown
        .iter()
        .enumerate()
        .map(|(i, h)| {
            Row::of(
                cols.iter()
                    .map(|c| {
                        let v = h.cells.get(c.key).cloned().unwrap_or_else(|| "-".into());
                        let mut cell =
                            Cell::tone(&v, Tone::warn_if(h.hot.contains(&c.key), Tone::Plain));
                        cell.href = link(t, i, c.key);
                        if c.key == "other" {
                            cell.tip = other_tip.clone();
                        }
                        cell
                    })
                    .collect(),
            )
        })
        .collect()
}

/// `39 of 64G`, or no data unless both are read.
fn gb_of(used: Option<f64>, total: Option<f64>) -> String {
    match (used, total) {
        (Some(u), Some(t)) => format!("{:.0} of {:.0}G", u / GIB, t / GIB),
        _ => NO_DATA.into(),
    }
}

/// A share as a cell with its meter, in its verdict's colour.
fn metered(v: Option<f64>, l: Level, hue: &'static str) -> Cell {
    Cell {
        meter: v.map(|f| Meter {
            frac: f,
            mark: None,
            hue: Some(if l == Level::Warn { "b-stalled" } else { hue }),
        }),
        ..Cell::tone(&pct(v), Tone::level(l))
    }
}

/// The machines table (section `machines`, and a pool page's machines): one row per machine, what
/// its job pods book, its CPU, load, memory, heat and disk, what runs there and what is next.
/// Narrowing keeps the machine, what it takes, what it runs and cpu longest. `name` is its head, none
/// for a hub that heads it itself.
pub fn machines_table(rows: &[Machine], v: &View, now: i64, name: Option<&str>) -> Table {
    let (shown, t) = v.summary(rows);
    let cols = vec![
        Col::new("machine", "machine", false, 0),
        Col::new("state", "state", false, 4),
        Col::new("booked", "booked", true, 1),
        Col::new("cpu", "cpu now", true, 3),
        Col::new("6h", "6h", true, 7),
        Col::new("load", "load", true, 5),
        Col::new("mem", "mem", true, 8),
        Col::new("temp", "temp", true, 9),
        Col::new("disk", "disk free", true, 10),
        Col::new("running", "running", false, 2).flex(14),
        Col::new("next", "next", false, 6).capped(44),
        Col::new("up", "up since", true, 11),
    ];
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, m)| machine_row(m, link(&t, i, "machine"), now))
        .collect();
    Table {
        pre: pre("machines"),
        id: table_id("machines").unwrap_or_default(),
        hint: "search, or -state:up",
        head: name.and_then(|n| head(n, &t, Tone::Plain, None)),
        cols,
        rows,
        empty: Some(Shown::note_kept("No machine reports.")),
        view: Some(t),
        ..Table::default()
    }
}

/// A machine's state, amber after a recent boot or in any state but up, muted with no reading.
fn state_cell(m: &Machine) -> Cell {
    Cell::tone(
        &m.rebooted
            .as_ref()
            .map_or(m.state.clone(), |r| format!("{}, {}", m.state, r.full())),
        match m.state.as_str() {
            _ if m.rebooted.is_some() => Tone::Warn,
            "up" => Tone::Plain,
            NO_DATA => Tone::Dim,
            _ => Tone::Warn,
        },
    )
}

/// What a machine's job pods book, with its meter and the split by class on hover.
fn booked_cell(m: &Machine, l: Level) -> Cell {
    let mut booked = m.booked_cell();
    if m.off > 0 {
        booked += &format!(" +{} off", m.off);
    }
    Cell {
        meter: m.booked.map(|b| Meter {
            frac: b.share(),
            mark: None,
            hue: Some("c1"),
        }),
        tip: (!m.split.is_empty()).then(|| Shown::note_kept(&Shown::joined(&m.split, "\n"))),
        ..Cell::tone(&booked, Tone::level(l))
    }
}

fn machine_row(m: &Machine, href: Option<String>, now: i64) -> Row {
    let lv = m.levels();
    let load = match m.load {
        None => Cell::new("-"),
        Some(l) => Cell::tone(
            &format!(
                "{l:.1}/{}",
                m.cores.map_or("?".into(), |c| format!("{c:.0}"))
            ),
            Tone::level(lv.load),
        ),
    };
    let mem = Cell {
        tip: Some(Shown::note_kept(&format!(
            "mem {}",
            gb_of(m.mem_used, m.mem_total)
        ))),
        ..metered(m.mem, lv.mem, "c3")
    };
    let disk = Cell {
        tip: Some(Shown::note_kept(&match m.disk {
            None => "no disk metrics for this name: nothing alerts on its disk".into(),
            Some(_) => format!("{} free", gb_of(m.disk_avail, m.disk_size)),
        })),
        ..Cell::tone(&pct(m.disk), Tone::level(lv.disk))
    };
    let running = Shown::joined(&m.running, ", ");
    Row::of(vec![
        Cell {
            href,
            ..Cell::new(&m.host)
        },
        state_cell(m),
        booked_cell(m, lv.booked),
        metered(m.cpu, lv.cpu, "c1"),
        Cell::new(&pct(m.cpu6h)),
        load,
        mem,
        m.temp.map_or(Cell::new("-"), |t| {
            Cell::tone(&format!("{t:.0}C"), Tone::level(lv.temp))
        }),
        disk,
        Cell::new(if running.is_empty() { "-" } else { &running }),
        Cell::new(
            &m.next
                .as_ref()
                .map_or("-".into(), |n| n.line(|s| dur_secs(s as f64))),
        ),
        Cell::tone(
            &m.boot.map_or("-".into(), |b| clock(b as i64, now)),
            Tone::Dim,
        ),
    ])
}

/// The job kinds table (section `pools`), the longest queue first: its jobs running and waiting,
/// how long one usually runs, its pass rate and the machines that take it (`Pool::machines_cell`).
fn pools_table(rows: &[Pool], v: &View) -> Table {
    let (shown, t) = v.summary(rows);
    let cols = vec![
        Col::new("pool", "kind", false, 0),
        Col::new("state", "state", false, 10),
        Col::new("running", "running", true, 2),
        Col::new("waiting", "waiting", true, 1).named(),
        Col::new("oldest", "oldest", true, 3),
        Col::new("done_1h", "done 1h", true, 8),
        Col::new("done_5h", "done 5h", true, 9),
        Col::new("done", "done 24h", true, 6),
        Col::new("usual", "usual", true, 7),
        Col::new("pass", "pass", true, 4),
        Col::new("machines", "machines", false, 5).capped(100),
    ];
    let num = |v: Option<f64>| v.map_or("-".into(), |x| format!("{x:.0}"));
    let secs = |v: Option<f64>| v.map_or("-".into(), dur_secs);
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let machines = p.val("machines").shown().unwrap_or_default();
            Row::of(vec![
                Cell {
                    href: link(&t, i, "pool"),
                    ..Cell::new(&p.pool)
                },
                pool_state_cell(p),
                Cell::new(&p.val("running").shown().unwrap_or_else(|| "-".into())),
                Cell::tone(
                    &num(p.waiting),
                    Tone::warn_if(p.waiting.is_some_and(|w| w > 0.0), Tone::Plain),
                ),
                Cell::new(&secs(p.oldest)),
                Cell::new(&num(p.done_1h)),
                Cell::new(&num(p.done_5h)),
                Cell::new(&num(p.done)),
                Cell::tone(&secs(p.usual), Tone::Dim),
                Cell::tone(&pct(p.pass), Tone::level(p.pass_level)),
                Cell::new(if machines.is_empty() { "-" } else { &machines }),
            ])
        })
        .collect();
    Table {
        pre: pre("pools"),
        id: table_id("pools").unwrap_or_default(),
        hint: "search",
        head: head("Job kinds", &t, Tone::Plain, None),
        cols,
        rows,
        empty: Some(Shown::note_kept("No job kind reports.")),
        view: Some(t),
        ..Table::default()
    }
}

/// A job kind's state: amber while it waits or is off, muted when idle or unread.
fn pool_state_cell(p: &Pool) -> Cell {
    let word = p.state();
    let tone = match word {
        "waiting" | "off" => Tone::Warn,
        "running" => Tone::Plain,
        _ => Tone::Dim,
    };
    Cell::tone(word, tone)
}

/// How many workflows wait and, while no filter hides one, the jobs in them: a row is a group of
/// jobs (one workflow of a repo and kind), its `n` the jobs in it.
fn waiting_count(rows: &[&Queued], t: &Summary) -> String {
    if t.shown != t.total {
        return format!("{} of {} workflows", t.shown, t.total);
    }
    let groups = counted(t.total, "workflow");
    match rows.iter().map(|q| q.n as usize).sum::<usize>() {
        0 => groups,
        jobs => format!("{groups}, {}", counted(jobs, "job")),
    }
}

/// The waiting table's columns, in draw order.
fn queued_cols() -> Vec<Col> {
    vec![
        Col::new("job", "job", false, 0).capped(44),
        Col::new("pool", "pool", false, 5),
        Col::new("ref", "ref", false, 4),
        Col::new("n", "n", true, 6),
        Col::new("wait", "wait", true, 1),
        Col::new("needs", "needs", false, 7),
        Col::new("can", "can run on", false, 3).flex(14),
        Col::new("starts", "starts", false, 2),
    ]
}

/// Who can take a waiting job: the runners that fit it, GitHub for a hosted label, else nobody.
fn queued_can(q: &Queued) -> String {
    if !q.can.is_empty() {
        (q.can.iter())
            .map(|f| format!("{} ({})", f.host, f.state))
            .collect::<Vec<_>>()
            .join(", ")
    } else if q.labels.is_empty() {
        "-".into()
    } else if q.hosted {
        "GitHub".into()
    } else {
        "nobody".into()
    }
}

/// One waiting job's row; `pool_href` links its pool cell.
fn queued_row(q: &Queued, pool_href: Option<String>) -> Row {
    let tone = if q.stuck { Tone::Bad } else { Tone::Plain };
    let can = queued_can(q);
    let starts = match q.starts {
        None => "-".into(),
        Some(0) => format!("now {}", q.at),
        Some(s) => format!("in {} {}", dur_secs(s as f64), q.at),
    };
    Row::of(vec![
        Cell::tone(&q.job, tone),
        Cell {
            href: pool_href,
            ..Cell::new(dash(&q.pool))
        },
        Cell::new(dash(&q.reference())),
        Cell::new(&q.n.to_string()),
        Cell::new(&dur_secs(q.wait as f64)),
        Cell::new(dash(&q.labels.join(", "))),
        Cell::tone(&can, tone),
        Cell::new(&starts),
    ])
}

/// The waiting jobs table (section `waiting`, and a pool page's waiting jobs), the longest wait
/// first: what each needs, who can take it and about when it starts there (`Queued::starts`, `-`
/// with no usual time); one nobody can take is red. `name` is its head.
pub fn queued_table(rows: &[Queued], v: &View, name: &str) -> Table {
    let (shown, t) = v.summary(rows);
    let rows_out = shown
        .iter()
        .enumerate()
        .map(|(i, q)| queued_row(q, link(&t, i, "pool")))
        .collect();
    Table {
        pre: pre("queued"),
        id: table_id("queued").unwrap_or_default(),
        hint: "search, or pool:unity can:razer-laptop",
        head: Some(Head {
            name: Shown::title(name),
            count: Some(waiting_count(&shown, &t)),
            tone: Tone::Plain,
            says: None,
            fold: None,
        }),
        cols: queued_cols(),
        rows: rows_out,
        empty: Some(Shown::note_kept("Nothing waiting.")),
        view: Some(t),
        ..Table::default()
    }
}

/// A pool page's tables and the prefix of each one's view keys in the URL, beside the tab's own
/// (`TABLES`): agent-web reads its keys under these and infra.js `POOL_TABLES` is written from them.
pub const POOL_TABLES: [(&str, &str); 2] = [("machines", "om"), ("waiting", "ow")];

/// The view each of a pool page's tables is drawn under.
#[derive(Debug, Default, Clone)]
pub struct PoolOpts {
    pub machines: View,
    pub waiting: View,
}

/// A pool page's machines running its jobs and the CI jobs waiting for it: the Machines tab's
/// table and Runners' waiting table, each under the page's own keys and id.
pub fn pool_page_of(
    machines: &[Machine],
    waiting: &[Queued],
    o: &PoolOpts,
    now: i64,
) -> Vec<Section> {
    let [(_, m), (_, w)] = POOL_TABLES;
    let section = |id, t: Table, pre, id_of| Section {
        id,
        head: None,
        parts: vec![Part::table(Table {
            pre,
            id: id_of,
            ..t
        })],
    };
    vec![
        section(
            "machines",
            machines_table(machines, &o.machines, now, Some("Machines")),
            m,
            "infra-om",
        ),
        section(
            "waiting",
            queued_table(waiting, &o.waiting, "Waiting"),
            w,
            "infra-ow",
        ),
    ]
}

mod machine;
mod providers;
pub use machine::{machine_page_of, MachineOpts, MACHINE_TABLES};
pub use providers::providers_section;
pub mod quarantine;
pub mod suites;

#[cfg(test)]
mod tests;
