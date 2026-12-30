//! Infra's CI runners section (layout id `ci`) described once: the head with the CI glance, the
//! runs that went red in a day or the green line, the red lines, the CI pool in units, one row per
//! CI machine and the runners table, folded until `e`. hub-tui's `pagedraw` and agent-web's
//! `page.js` only draw it.

use agent_core::fmt::{counted, dur_secs, pct};
use fleet_tools::text::dash;

use super::{head, link, pre, state_cell, table_id, Infra, Opts};
use crate::ci::{Ci, Slot};
use crate::display::Shown;
use crate::jobpods::{Units, TAKEN_BY};
use crate::links::{Kind, Link};
use crate::machines::Machine;
use crate::table::{PhoneTable, Row as _, Summary, View};
use crate::view::{Cell, Col, Fold, Head, Meter, Part, Row, Run, Table, Tone};

/// The CI machines table's phone card: the machine titles it, with its state, what it takes and what runs on it.
pub const MACHINES: PhoneTable = PhoneTable {
    columns: &[
        "machine", "state", "units", "taken", "real", "mem", "jobs", "running",
    ],
    lead: "machine",
    glance: &["state", "taken", "running"],
    status: "state",
};

/// The runners fold's key: the web keeps its state under it, the terminal opens it with `e`.
pub const PODS: &str = "ci-pods";

/// The section's head: the CI glance, red while a waiting job has no runner, amber after a run
/// went red in the last day (`failed`, the runs read's `Counts::recent_red`).
pub(super) fn ci_head(ci: &Ci, failed: Option<usize>) -> Head {
    let tone = if !ci.red.is_empty() {
        Tone::Bad
    } else {
        Tone::warn_if(failed.is_some_and(|n| n > 0), Tone::Plain)
    };
    // The glance's head is already a Shown, so it rides as it is rather than re-cut by `new`.
    Head {
        says: Some(ci.glance.head.clone()).filter(|s| !s.is_empty()),
        ..Head::new("CI runners", tone, None)
    }
}

/// The section's parts, in draw order.
pub(super) fn parts(i: &Infra, o: &Opts) -> Vec<Part> {
    let ci = &i.ci;
    let mut parts = vec![];
    if let Some(n) = o.failed.filter(|n| *n > 0) {
        // Opens Runs on its red chip, the red runs newest first.
        let href = format!("{}?bs=red", Link::to(Kind::Section, "infra/runs").href());
        parts.push(Part::Line {
            runs: vec![Run {
                tone: Tone::Warn,
                ..Run::link(&format!("{n} failed in 24h"), href)
            }],
        });
    } else if o.failed.is_some()
        && ci.glance.busy + ci.glance.queued == 0
        && ci.local.as_ref().is_some_and(|c| c.n == Some(0))
    {
        parts.push(Part::line(
            "green: nothing waiting or failed in 24h",
            Tone::Ok,
        ));
    }
    // A waiting job no online runner can take, worded by `hub_core::ci`: a live fault.
    parts.extend(ci.red.iter().map(|r| Part::line(r.full(), Tone::Bad)));
    if let Some(u) = &ci.glance.units {
        parts.extend(pool(u));
    }
    parts.push(Part::table(machines_table(&i.machines)));
    parts.push(runners(&ci.rows, &o.runners));
    parts
}

/// The CI pool in units (`jobpods::Units`): its head, the line of taken, free and real use, and
/// the TAKEN BY rows, each kind's share metered, the free row last and muted.
fn pool(u: &Units) -> Vec<Part> {
    let keys = ["kind", "pods", "each", "units", "share"];
    let drops = [0, 3, 4, 2, 1];
    let cols = (keys.into_iter().zip(TAKEN_BY).zip(drops).enumerate())
        .map(|(n, ((k, name), d))| Col::new(k, name, n > 0, d))
        .collect();
    let rows = (u.rows.iter().enumerate())
        .map(|(n, r)| {
            let by = u.by.get(n);
            let mut cells: Vec<Cell> = r.iter().map(|v| Cell::new(v)).collect();
            if let (Some(t), Some(share)) = (by, cells.last_mut()) {
                share.meter = (u.total > 0.0).then(|| Meter {
                    frac: t.units / u.total,
                    mark: None,
                    hue: Some("c1"),
                });
            }
            match by {
                Some(_) => Row::of(cells),
                None => Row::of(
                    cells
                        .into_iter()
                        .map(|c| Cell {
                            tone: Tone::Dim,
                            ..c
                        })
                        .collect(),
                ),
            }
        })
        .collect();
    vec![
        Part::line(u.head.full(), Tone::Head),
        Part::line(u.line.full(), Tone::warn_if(u.share() >= 1.0, Tone::Plain)),
        Part::table(Table {
            cols,
            rows,
            ..Table::default()
        }),
    ]
}

/// One row per CI machine, the fullest first: its units (allocatable cores, or the fixed slots of
/// a machine outside the pod pool, `Machine::slot_units`), the units every pod there takes and
/// their share, its real CPU, memory taken, and the jobs running there by kind. No view: the
/// Machines table is the one to sort and open.
fn machines_table(all: &[Machine]) -> Table {
    let mut ms: Vec<&Machine> = all.iter().filter(|m| m.carries_ci()).collect();
    ms.sort_by(|a, b| {
        b.ci_share()
            .total_cmp(&a.ci_share())
            .then_with(|| a.host.cmp(&b.host))
    });
    let cols = MACHINES.roled(vec![
        Col::new("machine", "machine", false, 0),
        Col::new("state", "state", false, 7),
        Col::new("units", "units", true, 4),
        Col::new("taken", "taken", true, 1).named(),
        Col::new("real", "real", true, 3),
        Col::new("mem", "mem", true, 6),
        Col::new("jobs", "jobs", true, 5),
        Col::new("running", "running", false, 2).flex(14).capped(80),
    ]);
    let rows = ms.iter().map(|m| machine_row(m)).collect::<Vec<_>>();
    Table {
        head: Some(Head {
            count: Some(rows.len().to_string()),
            ..Head::new("CI machines", Tone::Plain, None)
        }),
        cols,
        rows,
        empty: Some(Shown::note_kept("No CI machine reports.")),
        ..Table::default()
    }
}

fn machine_row(m: &Machine) -> Row {
    let b = m.booked.filter(crate::jobpods::Booked::on_ci);
    // A machine outside the pod pool counts its fixed slots, 1 job = 1 unit.
    let slots = m.slot_units();
    let (units, taken) = match (&b, &slots) {
        (Some(b), _) => (format!("{:.0}", b.cpu_alloc), b.taken_cell()),
        (None, Some(s)) => (s.units.to_string(), s.taken_cell()),
        (None, None) => ("-".into(), "-".into()),
    };
    let running = Shown::joined(&m.running, ", ");
    Row::of(vec![
        Cell {
            href: m.link("machine").map(|l| l.href()),
            ..Cell::new(&m.host)
        },
        state_cell(m),
        Cell::new(&units),
        Cell::tone(&taken, Tone::warn_if(m.ci_share() >= 1.0, Tone::Plain)),
        Cell::new(&pct(m.cpu)),
        Cell::new(&b.map_or("-".into(), |b| b.mem_cell())),
        Cell::new(&m.busy.to_string()),
        Cell::new(if running.is_empty() { "-" } else { &running }),
    ])
}

/// Every CI runner with a job, how long it has run against its usual; a late job is amber. Folded
/// under how many there are until `e`: the machine rows above say what runs where.
fn runners(rows: &[Slot], v: &View) -> Part {
    let (shown, t) = v.summary(rows);
    if t.total == 0 {
        return Part::line("No runner is running a job.", Tone::Dim);
    }
    let name = format!("{} running, one per pod", counted(t.total, "job"));
    Part::Fold {
        fold: Fold::keyed(PODS, 'e'),
        name: Shown::note_kept(&name),
        parts: vec![Part::table(runners_table(&shown, t))],
    }
}

fn runners_table(shown: &[&Slot], t: Summary) -> Table {
    let secs = |v: Option<i64>| v.map_or("-".to_string(), |s| dur_secs(s as f64));
    let rows = (shown.iter().enumerate())
        .map(|(i, r)| {
            Row::of(vec![
                Cell {
                    href: link(&t, i, "host"),
                    ..Cell::new(&r.host)
                },
                Cell::new(&r.slot),
                Cell::new(&r.state),
                Cell {
                    href: link(&t, i, "pool"),
                    ..Cell::tone(dash(&r.pool), Tone::Dim)
                },
                match r.late {
                    true => Cell::tone(&format!("{}!", secs(r.ran)), Tone::Warn),
                    false => Cell::new(&secs(r.ran)),
                },
                Cell::tone(&secs(r.usual), Tone::Dim),
                Cell::new(dash(&r.job)),
                Cell::tone(dash(&r.reference()), Tone::Dim),
            ])
        })
        .collect();
    Table {
        pre: pre("runners"),
        id: table_id("runners").unwrap_or_default(),
        hint: "search, or host:razer-laptop pool:unity",
        head: head("Runners", &t, Tone::Plain, None),
        cols: vec![
            Col::new("host", "host", false, 0),
            Col::new("slot", "slot", false, 5),
            Col::new("state", "state", false, 1),
            Col::new("pool", "pool", false, 6),
            Col::new("ran", "ran", true, 2),
            Col::new("usual", "usual", true, 7),
            Col::new("job", "job", false, 3).capped(40),
            Col::new("ref", "ref", false, 4).capped(40),
        ],
        rows,
        empty: Some(Shown::note_kept("No runner reports.")),
        view: Some(t),
        ..Table::default()
    }
}
