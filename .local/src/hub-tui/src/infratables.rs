//! Infra's five tables (Machines: space, machines and pools; Runners: runners and queued), drawn
//! from the rows `hub_core` builds once for both surfaces (`hub_core::workload`,
//! `hub_core::machines`, `hub_core::ci`) on the
//! shared data table. Each table keeps its own view; the tables of the inner tab shown take the
//! table keys (`/ f s S x`) one at a time, and `c` passes them to the next. agent-web draws the
//! same rows from the same summary.

use hub_core::ci::{Queued, Slot};
use hub_core::infra::Infra;
use hub_core::jobpods::Booked;
use hub_core::links::Link;
use hub_core::machines::{Machine, Pool, SlotUnits};
use hub_core::table::Row;
use hub_core::workload::{self, HostSpace};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::{DataTable, Took};
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{clock, dash, pct, Palette};
use agent_core::fmt::dur_secs;

/// The tables, an index here being a table's view. Space came last, so the keys still open on
/// Machines though Space is drawn above it.
pub const TABLES: [&str; 5] = ["machines", "pools", "runners", "queued", "space"];

/// Each table's view, and which one has the keys.
#[derive(Debug, Default)]
pub struct InfraTables {
    pub views: [DataTable; 5],
    pub at: usize,
    /// The Runners tab shows each job pod's row (`e`); folded, the machine rows say what runs.
    pub pods: bool,
    /// A key moved the selection, so the next draw scrolls it into view.
    pub follow: bool,
}

impl InfraTables {
    /// The tables an inner tab shows, as indexes into `TABLES`.
    pub fn on(inner: &str) -> &'static [usize] {
        match inner {
            "machines" => &[0, 1, 4],
            "runners" => &[2, 3],
            _ => &[],
        }
    }

    /// Its rows are picked with j/k and opened with Enter: Machines only; Runners' rows open
    /// nothing (a slot's run is on Runs).
    pub fn picks(inner: &str) -> bool {
        inner == "machines"
    }

    /// The table with the keys on this inner tab: the one last given them, else its first.
    pub fn focus(&self, inner: &str) -> Option<usize> {
        let on = Self::on(inner);
        on.contains(&self.at)
            .then_some(self.at)
            .or(on.first().copied())
    }

    /// The keys pass to the inner tab's next table, wrapping.
    pub fn cycle(&mut self, inner: &str) {
        let on = Self::on(inner);
        if let Some(i) = self
            .focus(inner)
            .and_then(|f| on.iter().position(|x| *x == f))
        {
            self.at = on[(i + 1) % on.len()];
        }
    }

    /// The view of table `name`, for a link or alias that opens it under a chip.
    pub fn view(&mut self, name: &str) -> Option<&mut DataTable> {
        let i = TABLES.iter().position(|t| *t == name)?;
        self.at = i;
        Some(&mut self.views[i])
    }

    /// A table key for the inner tab's table with the keys; `f` steps over the chips these rows
    /// show, so it needs them. Esc with nothing to clear is not the table's, so the page can
    /// take it.
    pub fn key(&mut self, infra: Option<&Infra>, inner: &str, code: KeyCode) -> Took {
        let Some(i) = self.focus(inner) else {
            return Took::No;
        };
        if inner == "runners"
            && code == KeyCode::Char('e')
            && self.views.iter().all(|v| v.typing.is_none())
        {
            self.pods = !self.pods;
            return Took::View;
        }
        if inner == "runners" && !self.pods {
            // The pod table is folded: no table here takes a key, only `e`.
            return Took::No;
        }
        self.at = i;
        let t = &mut self.views[i];
        if code == KeyCode::Esc && t.typing.is_none() {
            if t.is_default() {
                return Took::No;
            }
            t.clear();
            return Took::View;
        }
        if !DataTable::owns(code) && t.typing.is_none() {
            return Took::No;
        }
        if code == KeyCode::Char('f') && t.typing.is_none() {
            let Some(r) = infra else {
                return Took::No;
            };
            let v = &mut t.view;
            match i {
                0 => v.cycle_shown(&r.machines),
                1 => v.cycle_shown(&r.pools),
                2 => v.cycle_shown(&r.ci.rows),
                4 => v.cycle_shown(&r.space.rows()),
                _ => v.cycle_shown(&r.ci.queue),
            }
            t.sel = 0;
            return Took::View;
        }
        match i {
            0 => t.key::<Machine>(code),
            1 => t.key::<Pool>(code),
            2 => t.key::<Slot>(code),
            4 => t.key::<HostSpace>(code),
            _ => t.key::<Queued>(code),
        }
    }

    /// The rows the table with the keys shows, at most its cap: what j/k step through.
    fn shown_len(&self, infra: &Infra, i: usize) -> usize {
        let v = &self.views[i].view;
        match i {
            0 => v.apply(&infra.machines).len(),
            1 => v.apply(&infra.pools).len(),
            2 => v.apply(&infra.ci.rows).len(),
            4 => v.apply(&infra.space.rows()).len(),
            _ => v.apply(&infra.ci.queue).len(),
        }
    }

    /// j/k, g/G and Home/End move the selection in the table with the keys; PgUp/PgDn and
    /// Ctrl-d/u stay the page's scroll.
    pub fn moves(&mut self, infra: Option<&Infra>, inner: &str, k: KeyEvent) -> bool {
        let (Some(infra), Some(i)) = (infra, self.focus(inner)) else {
            return false;
        };
        if !Self::picks(inner) {
            return false;
        }
        if !DataTable::is_row_key(k.code) {
            return false;
        }
        let n = self.shown_len(infra, i);
        self.at = i;
        let moved = self.views[i].moves(k, n, 1);
        self.follow |= moved;
        moved
    }

    /// What Enter opens: the selected row's record in the table with the keys (`Row::link`).
    pub fn opens(&self, infra: Option<&Infra>, inner: &str) -> Option<Link> {
        let (infra, i) = (infra?, self.focus(inner)?);
        if !Self::picks(inner) {
            return None;
        }
        let t = &self.views[i];
        fn sel<R: Row>(t: &DataTable, rows: &[R]) -> Option<Link> {
            DataTable::opens(*t.view.apply(rows).get(t.sel)?)
        }
        match i {
            0 => sel(t, &infra.machines),
            1 => sel(t, &infra.pools),
            2 => sel(t, &infra.ci.rows),
            4 => sel(t, &infra.space.rows()),
            _ => sel(t, &infra.ci.queue),
        }
    }

    /// Table `name` drawn from `infra`, its head carrying its chips and, when it has the keys,
    /// what they are.
    pub fn draw(
        &self,
        infra: &Infra,
        name: &str,
        inner: &str,
        p: Palette,
        now: i64,
        w: usize,
    ) -> Vec<Line<'static>> {
        let Some(i) = TABLES.iter().position(|t| *t == name) else {
            return vec![];
        };
        let d = Draw {
            t: &self.views[i],
            keys: self.focus(inner) == Some(i),
            picks: Self::picks(inner),
            more: Self::on(inner).len() > 1,
            p,
            w,
        };
        match i {
            0 => {
                let mut out = machines(&d, &infra.machines, now);
                out.extend(
                    infra
                        .ci
                        .glance
                        .pending_line
                        .as_ref()
                        .map(|l| Line::styled(l.text().to_string(), p.warn())),
                );
                out
            }
            1 => pools(&d, &infra.pools),
            2 if self.pods => {
                let mut out = runners(&d, &infra.ci.rows);
                out.push(Line::styled("e folds the pod rows", p.dim()));
                out
            }
            2 => folded(&d, &infra.ci.rows),
            4 => space(&d, &infra.space),
            _ => queued(&d, &infra.ci.queue),
        }
    }
}

/// One row per CI machine and nothing under it: its units (allocatable cores, or the fixed slots
/// of a machine outside the pod pool, `Machine::slot_units`), the units every
/// pod there takes and their share, its real CPU, memory
/// taken, and the jobs running there by kind. The per-pod rows are `runners`, folded until `e`.
/// Drawn with no view and no keys: the Machines tab's table is the one to sort and open.
pub fn ci_machines(infra: &Infra, p: Palette, w: usize) -> Vec<Line<'static>> {
    let t = DataTable::default();
    let d = Draw {
        t: &t,
        keys: false,
        picks: false,
        more: false,
        p,
        w,
    };
    let mut rows: Vec<Machine> = infra
        .machines
        .iter()
        .filter(|m| m.carries_ci())
        .cloned()
        .collect();
    rows.sort_by(|a, b| {
        b.ci_share()
            .total_cmp(&a.ci_share())
            .then_with(|| a.host.cmp(&b.host))
    });
    ci_machine_rows(&d, &rows)
}

const CI_MACHINE_HEAD: [&str; 8] = [
    "MACHINE", "STATE", "UNITS", "TAKEN", "REAL", "MEM", "JOBS", "RUNNING",
];

fn ci_machine_rows(d: &Draw, rows: &[Machine]) -> Vec<Line<'static>> {
    let p = d.p;
    d.table(
        "CI MACHINES".into(),
        rows,
        "no CI machine reports",
        None,
        |m| {
            // A recent boot cut whatever ran there: amber, and said beside the state.
            let state = match m.state.as_str() {
                _ if m.rebooted.is_some() => p.warn(),
                "up" => Style::default(),
                hub_core::reading::NO_DATA => p.dim(),
                _ => p.warn(),
            };
            let b = m.booked.filter(Booked::on_ci);
            // A machine outside the pod pool counts its fixed slots, 1 job = 1 unit.
            let slots = m.slot_units();
            let or_dash = |f: fn(&Booked) -> String, slot: fn(&SlotUnits) -> String| {
                b.as_ref()
                    .map(f)
                    .or_else(|| slots.as_ref().map(slot))
                    .unwrap_or_else(|| "-".into())
            };
            vec![
                m.host.clone().into(),
                cell(
                    m.rebooted
                        .as_ref()
                        .map_or(m.state.clone(), |r| format!("{}, {r}", m.state)),
                    state,
                ),
                or_dash(|b| format!("{:.0}", b.cpu_alloc), |s| s.units.to_string()).into(),
                match m.ci_share() >= 1.0 {
                    true => cell(or_dash(|b| b.taken_cell(), |s| s.taken_cell()), p.warn()),
                    false => or_dash(|b| b.taken_cell(), |s| s.taken_cell()).into(),
                },
                pct(m.cpu).into(),
                b.map_or("-".into(), |b| b.mem_cell()).into(),
                m.busy.to_string().into(),
                dash(hub_core::display::Shown::joined(&m.running, ", ")).into(),
            ]
        },
        Table {
            header: CI_MACHINE_HEAD.to_vec(),
            keep: vec![0, 3, 7, 4, 2, 6, 5, 1],
            right: vec![2, 3, 4, 5, 6],
            cap: vec![(7, 80)],
            flex: Some(7),
            flexmin: 14,
            ..Default::default()
        },
    )
}

/// A pool page's machines, a blank line, and its waiting jobs (`pooltab`), drawn with the tab's
/// own cells: hub-core's order, no view, no keys.
pub fn page_tables(
    rows: &[Machine],
    waiting: &[Queued],
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let t = DataTable::default();
    let d = Draw {
        t: &t,
        keys: false,
        picks: false,
        more: false,
        p,
        w,
    };
    let mut out = machines(&d, rows, now);
    out.push(Line::raw(""));
    out.extend(queued(&d, waiting));
    out
}

/// What one table is drawn with.
struct Draw<'a> {
    t: &'a DataTable,
    /// It has the table keys.
    keys: bool,
    /// Its selected row is marked (`InfraTables::picks`).
    picks: bool,
    /// Another table on the inner tab can take them (`c`).
    more: bool,
    p: Palette,
    w: usize,
}

impl Draw<'_> {
    /// The head line (title, chips, query, sort, keys), then the table, or a line saying why
    /// there is none. `cap` rows at most, the rest a `+N more` line.
    fn table<R: Row>(
        &self,
        title: String,
        rows: &[R],
        empty: &'static str,
        cap: Option<usize>,
        cells: impl Fn(&R) -> Vec<Cell>,
        shape: Table,
    ) -> Vec<Line<'static>> {
        let p = self.p;
        if rows.is_empty() && self.t.is_default() {
            return vec![clip_line(
                Line::from(vec![
                    Span::styled(title, p.head()),
                    Span::raw("  "),
                    Span::styled(empty, p.dim()),
                ]),
                self.w,
            )];
        }
        let mut head = vec![Span::styled(title, p.head()), Span::raw("  ")];
        head.extend(self.t.status(rows, p));
        if self.keys {
            let c = if self.more { ", c next table" } else { "" };
            head.push(Span::styled(format!("   [/ f s S x{c}]"), p.dim()));
        }
        let mut out = vec![clip_line(Line::from(head), self.w)];
        out.extend(DataTable::legend::<R>(p, self.w));
        let shown = self.t.view.apply(rows);
        if shown.is_empty() {
            out.push(Line::styled(
                "no row matches (/ query, f state, x clears)",
                p.dim(),
            ));
            return out;
        }
        let n = cap.unwrap_or(shown.len()).min(shown.len());
        let mut lines = Table {
            rows: shown[..n].iter().map(|r| cells(r)).collect(),
            mark: self.t.mark::<R>(),
            ..shape
        }
        .fit(self.w, p.head());
        // The table with the keys marks its selected row, which Enter opens.
        if self.keys && self.picks {
            if let Some(l) = lines.get_mut(self.t.sel.min(n.saturating_sub(1)) + 1) {
                l.style = p.sel();
            }
        }
        out.extend(lines);
        if shown.len() > n {
            out.push(Line::styled(
                format!("+{} more: / or f narrows", shown.len() - n),
                p.dim(),
            ));
        }
        out
    }
}

fn num(v: Option<f64>) -> Cell {
    v.map_or("-".into(), |x| format!("{x:.0}").into())
}

/// One row per machine that reports its cores (`hub_core::workload::HostSpace`): its cores, what
/// is free, a runaway owner (amber where hub-core marks it), a column per owner class headed by
/// `Space::labels` (a slot no class fills is not drawn), then free memory and disk of the total.
/// Narrowing keeps the machine, what is free, a runaway, memory and other longest, then the
/// busiest classes: other is ahead of every class because it is the cores no owner claims and the
/// only trace of the classes folded past the cap.
fn space(d: &Draw, sp: &workload::Space) -> Vec<Line<'static>> {
    let p = d.p;
    let cols = HostSpace::COLUMNS;
    let header: Vec<&'static str> = cols
        .iter()
        .map(|k| {
            sp.labels
                .get(k)
                .map_or("", |l| workload::intern(&l.to_uppercase()))
        })
        .collect();
    let at = |k: &str| cols.iter().position(|c| *c == k).unwrap_or(0);
    let shown = |ks: &[&str]| -> Vec<usize> {
        ks.iter()
            .filter(|k| sp.labels.contains_key(*k))
            .map(|k| at(k))
            .collect()
    };
    let mut keep = shown(&["machine", "free", "runaway", "mem", "other"]);
    keep.extend(
        cols.iter()
            .enumerate()
            .filter(|(_, k)| k.starts_with('c') && k.len() == 2 && sp.labels.contains_key(*k))
            .map(|(i, _)| i),
    );
    keep.extend(shown(&["cores", "disk"]));
    d.table(
        "BY MACHINE".into(),
        &sp.rows(),
        "no machine reports its cores",
        None,
        |h| {
            cols.iter()
                .map(|k| {
                    let text = h.cells.get(k).cloned().unwrap_or_else(|| "-".into());
                    match h.hot.contains(k) {
                        true => cell(text, p.warn()),
                        false => text.into(),
                    }
                })
                .collect()
        },
        Table {
            header,
            keep,
            right: (1..cols.len()).filter(|i| *i != at("runaway")).collect(),
            cap: vec![(at("machine"), 20), (at("runaway"), 22)],
            ..Default::default()
        },
    )
}

/// `Machine::COLUMNS` in capitals.
const MACHINE_HEAD: [&str; 12] = [
    "MACHINE", "STATE", "BOOKED", "CPU", "6H", "LOAD", "MEM", "TEMP", "DISK", "RUNNING", "NEXT",
    "UP",
];

/// What its job pods book of its CPU and memory, as a bar of the fuller share and the counts:
/// `[#...] 5.1/32 4.0G/92G`, `-` on no CI node, then its runners down. Amber once a resource
/// is fully booked or a runner is down.
fn booked(m: &Machine, p: crate::fmt::Palette) -> Cell {
    const WIDTH: usize = 4;
    let share = m.booked.map_or(0.0, |b| b.share());
    let text = match m.booked {
        Some(_) => {
            let (on, off) = crate::fmt::bar(Some((share * 100.0).round() as u32), None, WIDTH);
            format!("[{on}{off}] {}", m.booked_cell())
        }
        None => m.booked_cell(),
    };
    let style = p.hue(m.levels().booked);
    match m.off {
        0 => cell(text, style),
        n => cell(format!("{text} +{n} off"), style),
    }
}

/// One row per machine. Narrowing keeps the machine, what it takes, what it runs and cpu longest.
fn machines(d: &Draw, rows: &[Machine], now: i64) -> Vec<Line<'static>> {
    let p = d.p;
    d.table(
        "MACHINES".into(),
        rows,
        "no machine reports",
        None,
        |m| {
            let state = match m.state.as_str() {
                "up" => Style::default(),
                hub_core::reading::NO_DATA => p.dim(),
                _ => p.warn(),
            };
            let lv = m.levels();
            let load = match (m.load, m.cores) {
                (None, _) => "-".into(),
                (Some(l), c) => cell(
                    format!("{l:.1}/{}", c.map_or("?".into(), |c| format!("{c:.0}"))),
                    p.hue(lv.load),
                ),
            };
            let temp = match m.temp {
                None => "-".into(),
                Some(t) => cell(format!("{t:.0}C"), p.hue(lv.temp)),
            };
            vec![
                m.host.clone().into(),
                cell(&m.state, state),
                booked(m, p),
                cell(pct(m.cpu), p.hue(lv.cpu)),
                pct(m.cpu6h).into(),
                load,
                cell(pct(m.mem), p.hue(lv.mem)),
                temp,
                cell(pct(m.disk), p.hue(lv.disk)),
                dash(hub_core::display::Shown::joined(&m.running, ", ")).into(),
                m.next
                    .as_ref()
                    .map_or("-".into(), |n| n.line(|s| dur_secs(s as f64)).into()),
                m.boot.map_or("-".into(), |b| clock(b as i64, now).into()),
            ]
        },
        Table {
            header: MACHINE_HEAD.to_vec(),
            keep: vec![0, 2, 9, 3, 1, 5, 10, 4, 6, 7, 8, 11],
            right: vec![2, 3, 4, 5, 6, 7, 8],
            cap: vec![(9, 56), (10, 44)],
            flex: Some(9),
            flexmin: 14,
            flexkeep: true,
            ..Default::default()
        },
    )
}

const POOL_HEAD: [&str; 10] = [
    "KIND", "RUNNING", "WAITING", "OLDEST", "DONE 1H", "DONE 5H", "DONE 24H", "USUAL", "PASS",
    "MACHINES",
];

/// One row per job kind, the longest queue first: its jobs running, waiting, how long one usually
/// runs and the machines that take it (`Pool::machines_cell`).
fn pools(d: &Draw, rows: &[Pool]) -> Vec<Line<'static>> {
    let p = d.p;
    let shown = |r: &Pool, col: &str| r.val(col).shown().unwrap_or_default();
    d.table(
        "JOB KINDS".into(),
        rows,
        "no job kind reports",
        None,
        |r| {
            vec![
                r.pool.clone().into(),
                num(r.running),
                match r.waiting {
                    Some(x) if x > 0.0 => cell(format!("{x:.0}"), p.warn()),
                    v => num(v),
                },
                r.oldest.map_or("-".into(), |s| dur_secs(s).into()),
                num(r.done_1h),
                num(r.done_5h),
                num(r.done),
                r.usual.map_or("-".into(), |s| dur_secs(s).into()),
                cell(pct(r.pass), p.hue(r.pass_level)),
                dash(shown(r, "machines")).into(),
            ]
        },
        Table {
            header: POOL_HEAD.to_vec(),
            keep: vec![0, 2, 1, 3, 8, 9, 6, 7, 4, 5],
            right: vec![1, 2, 3, 4, 5, 6, 7, 8],
            cap: vec![(9, 100)],
            ..Default::default()
        },
    )
}

/// The runners table folded: how many job rows it holds and what shows them.
fn folded(d: &Draw, rows: &[Slot]) -> Vec<Line<'static>> {
    let text = if rows.is_empty() {
        "no runner is running a job".to_string()
    } else {
        format!("{} jobs running, one per pod: e shows each", rows.len())
    };
    vec![clip_line(
        Line::from(vec![
            Span::styled("RUNNERS", d.p.head()),
            Span::raw("  "),
            Span::styled(text, d.p.dim()),
        ]),
        d.w,
    )]
}

const SLOT_HEAD: [&str; 8] = [
    "HOST", "SLOT", "STATE", "POOL", "RAN", "USUAL", "JOB", "REF",
];

/// Every CI runner with a job, how long it has run against its usual; a late job is amber.
fn runners(d: &Draw, rows: &[Slot]) -> Vec<Line<'static>> {
    let p = d.p;
    let secs = |v: Option<i64>| v.map_or("-".to_string(), |s| dur_secs(s as f64));
    d.table(
        "RUNNERS".into(),
        rows,
        "no runner is running a job",
        None,
        |r| {
            vec![
                r.host.clone().into(),
                r.slot.clone().into(),
                cell(&r.state, Style::default()),
                dash(&r.pool).into(),
                if r.late {
                    cell(format!("{}!", secs(r.ran)), p.warn())
                } else {
                    secs(r.ran).into()
                },
                secs(r.usual).into(),
                dash(&r.job).into(),
                dash(r.reference()).into(),
            ]
        },
        Table {
            header: SLOT_HEAD.to_vec(),
            keep: vec![0, 2, 4, 6, 7, 1, 3, 5],
            right: vec![4, 5],
            cap: vec![(6, 40), (7, 40)],
            ..Default::default()
        },
    )
}

const QUEUED_HEAD: [&str; 8] = [
    "JOB",
    "POOL",
    "REF",
    "N",
    "WAIT",
    "NEEDS",
    "CAN RUN ON",
    "STARTS",
];

/// The waiting jobs, what each needs, who can take it and about when it starts there
/// (`Queued::starts`, `-` with no usual time); one nobody can take is red.
fn queued(d: &Draw, rows: &[Queued]) -> Vec<Line<'static>> {
    let p = d.p;
    d.table(
        "WAITING".into(),
        rows,
        "nothing waiting",
        None,
        |q| {
            let s = if q.stuck { p.bad() } else { Style::default() };
            let can = if !q.can.is_empty() {
                q.can
                    .iter()
                    .map(|f| format!("{} ({})", f.host, f.state))
                    .collect::<Vec<_>>()
                    .join(", ")
            } else if q.labels.is_empty() {
                "-".into()
            } else if q.hosted {
                "GitHub".into()
            } else {
                "nobody".into()
            };
            vec![
                cell(&q.job, s),
                dash(&q.pool).into(),
                dash(q.reference()).into(),
                q.n.to_string().into(),
                dur_secs(q.wait as f64).into(),
                dash(q.labels.join(", ")).into(),
                cell(can, s),
                match q.starts {
                    None => "-".into(),
                    Some(0) => format!("now {}", q.at).into(),
                    Some(t) => format!("in {} {}", dur_secs(t as f64), q.at).into(),
                },
            ]
        },
        Table {
            header: QUEUED_HEAD.to_vec(),
            keep: vec![0, 4, 7, 6, 2, 1, 3, 5],
            flex: Some(6),
            flexmin: 14,
            right: vec![3, 4],
            cap: vec![(0, 44)],
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;

    fn text(t: &InfraTables, i: &Infra, name: &str, inner: &str, w: usize) -> String {
        t.draw(i, name, inner, Palette { no_color: true }, 0, w)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn infra() -> Infra {
        crate::board::tests::built(&crate::board::tests::fixture())
    }

    #[test]
    fn ci_machines_omit_free_at_every_width() {
        let i = infra();
        for width in [80, 120, 200] {
            let rows: Vec<String> = ci_machines(&i, Palette { no_color: true }, width)
                .iter()
                .map(plain)
                .collect();
            let header = rows.iter().find(|r| r.starts_with("MACHINE ")).unwrap();
            assert!(!header.split_whitespace().any(|c| c == "FREE"), "{rows:?}");
            assert!(header.contains("TAKEN"), "{rows:?}");
            if width >= 120 {
                assert!(header.contains("REAL"), "{rows:?}");
            }
            assert!(header.contains("RUNNING"), "{rows:?}");
        }
    }

    #[test]
    fn a_ci_machine_that_rebooted_says_so_in_its_state() {
        let mut i = infra();
        let m = i.machines.iter_mut().find(|m| m.carries_ci()).unwrap();
        m.rebooted = Some(hub_core::display::Shown::note("rebooted 5m ago"));
        let host = m.host.clone();
        let rows: Vec<String> = ci_machines(&i, Palette { no_color: true }, 200)
            .iter()
            .map(plain)
            .collect();
        let row = rows.iter().find(|r| r.starts_with(&host)).unwrap();
        assert!(row.contains(", rebooted 5m ago"), "{rows:?}");
    }

    /// A machine outside the pod pool counts 1 job = 1 unit, MEM `-`, and sorts with full nodes.
    #[test]
    fn a_slot_machine_reads_its_slots_as_units() {
        let mut i = infra();
        i.machines.retain(|m| m.host != "mac-mini");
        i.machines.push(Machine {
            host: "mac-mini".into(),
            state: "up".into(),
            busy: 1,
            slot_busy: 1,
            slots: 1,
            running: vec![hub_core::display::Shown::sub("[macos] platform")],
            ..Default::default()
        });
        let rows: Vec<String> = ci_machines(&i, Palette { no_color: true }, 200)
            .iter()
            .map(plain)
            .collect();
        let row = rows.iter().find(|r| r.starts_with("mac-mini")).unwrap();
        let cells: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(
            cells[..6],
            ["mac-mini", "up", "1", "1", "100%", "-"],
            "{rows:?}"
        );
        assert_eq!(cells[6..], ["-", "1", "[macos]", "platform"], "{rows:?}");
        let at = |h: &str| rows.iter().position(|r| r.starts_with(h)).unwrap();
        for m in i
            .machines
            .iter()
            .filter(|m| m.carries_ci() && m.ci_share() < 1.0)
        {
            assert!(at("mac-mini") < at(&m.host), "{} first: {rows:?}", m.host);
        }
    }

    #[test]
    fn every_table_draws_its_rows_under_its_chips_from_the_shared_rows() {
        let (t, i) = (InfraTables::default(), infra());
        let m = text(&t, &i, "machines", "machines", 200);
        assert!(m.starts_with("MACHINES  all "), "{m}");
        assert!(
            m.contains("[/ f s S x, c next table]"),
            "the first table has the keys: {m}"
        );
        for h in ["MACHINE", "BOOKED", "RUNNING", "NEXT", "UP"] {
            assert!(m.contains(h), "{h}: {m}");
        }
        assert!(!m.contains("GOVERNOR") && !m.contains("POWER"), "{m}");
        for host in i.machines.iter().map(|m| m.host.as_str()) {
            assert!(m.contains(host), "{host}: {m}");
        }
        let p = text(&t, &i, "pools", "machines", 200);
        assert!(
            p.starts_with("JOB KINDS  all ") && !p.contains("[/ f"),
            "{p}"
        );
        assert!(p.contains("WAITING") && p.contains("unity"), "{p}");
        // The runners tab folds its pod rows into one line until `e` opens them.
        let folded = text(&t, &i, "runners", "runners", 200);
        assert!(
            folded.starts_with("RUNNERS  3 jobs running, one per pod: e shows each"),
            "{folded}"
        );
        let open = InfraTables {
            pods: true,
            ..Default::default()
        };
        let r = text(&open, &i, "runners", "runners", 200);
        assert!(r.starts_with("RUNNERS  all ") && r.contains("[/ f"), "{r}");
    }

    #[test]
    fn e_opens_and_folds_the_pod_rows_on_the_runners_tab_only() {
        let (mut t, i) = (InfraTables::default(), infra());
        assert!(!t.pods);
        assert_eq!(t.key(Some(&i), "machines", KeyCode::Char('e')), Took::No);
        assert!(!t.pods, "the machines tab has no pod rows to open");
        assert_eq!(t.key(Some(&i), "runners", KeyCode::Char('e')), Took::View);
        assert!(t.pods);
        let r = text(&t, &i, "runners", "runners", 200);
        assert!(r.starts_with("RUNNERS  all "), "{r}");
        assert_eq!(t.key(Some(&i), "runners", KeyCode::Char('e')), Took::View);
        assert!(!t.pods);
    }

    #[test]
    fn the_keys_go_to_the_inner_tabs_table_in_turn_and_change_only_its_view() {
        let (mut t, i) = (InfraTables::default(), infra());
        assert_eq!(t.key(Some(&i), "machines", KeyCode::Char('f')), Took::View);
        assert_eq!(t.views[0].view.state, "busy");
        assert!(t.views[1].view.is_default());
        let m = text(&t, &i, "machines", "machines", 200);
        let busy = i.machines.iter().filter(|m| m.busy > 0).count();
        assert_eq!(
            m.lines().count(),
            2 + busy,
            "the head, the header and the busy machines: {m}"
        );
        t.cycle("machines");
        assert_eq!(t.focus("machines"), Some(1));
        t.cycle("machines");
        assert_eq!(t.focus("machines"), Some(4), "then Space");
        t.cycle("machines");
        assert_eq!(t.focus("machines"), Some(0), "c wraps");
        // On Runners the keys are its own tables'; Esc clears a view, then is the page's.
        assert_eq!(t.focus("runners"), Some(2));
        assert_eq!(t.key(Some(&i), "machines", KeyCode::Esc), Took::View);
        assert!(t.views[0].view.is_default());
        assert_eq!(t.key(Some(&i), "machines", KeyCode::Esc), Took::No);
        assert_eq!(t.key(Some(&i), "jobs", KeyCode::Char('f')), Took::No);
    }

    #[test]
    fn an_alias_opens_machines_under_its_chip() {
        let mut t = InfraTables::default();
        t.view("machines").unwrap().view.state = "cloud".into();
        assert_eq!(t.focus("machines"), Some(0));
        let i = infra();
        let m = text(&t, &i, "machines", "machines", 200);
        for h in i.machines.iter().filter(|m| m.site != "cloud") {
            assert!(!m.contains(&format!("\n{} ", h.host)), "{}: {m}", h.host);
        }
    }
}
