//! Infra's five tables' views (Machines: space, machines and pools; Runners: runners and queued)
//! on the shared data table. Each table keeps its own view; the tables of the inner tab shown take
//! the table keys (`/ f s S x`) one at a time, and `c` passes them to the next. The Machines tab's
//! three are described by `hub_core::infra::page` and drawn by `pagedraw` (`board::infra`), as
//! agent-web draws them; this file draws the Runners tab's two from `hub_core::ci`.

use hub_core::ci::{Queued, Slot};
use hub_core::infra::Infra;
use hub_core::jobpods::Booked;
use hub_core::links::Link;
use hub_core::machines::{Machine, Pool, SlotUnits};
use hub_core::table::{Row, View};
use hub_core::workload::HostSpace;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::{DataTable, Took};
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{dash, pct, Palette};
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

    /// Table `name`'s index in `TABLES`, its view's.
    pub fn index(name: &str) -> Option<usize> {
        TABLES.iter().position(|t| *t == name)
    }

    /// The element id of table `i` when `hub_core::infra::page` describes it (`table_id`).
    pub fn id(i: usize) -> Option<&'static str> {
        hub_core::infra::page::table_id(TABLES.get(i)?)
    }

    /// The view of table `name`, for a link or alias that opens it under a chip.
    pub fn view(&mut self, name: &str) -> Option<&mut DataTable> {
        let i = Self::index(name)?;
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
        w: usize,
    ) -> Vec<Line<'static>> {
        let Some(i) = Self::index(name) else {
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
            2 if self.pods => {
                let mut out = runners(&d, &infra.ci.rows);
                out.push(Line::styled("e folds the pod rows", p.dim()));
                out
            }
            2 => folded(&d, &infra.ci.rows),
            3 => queued(&d, &infra.ci.queue),
            // Space, Machines and Job kinds are `hub_core::infra::page`'s, drawn by `pagedraw`.
            _ => vec![],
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

/// A pool page's machines (`hub_core::infra::page::machines_table`, the Machines tab's table under
/// no view, drawn by `pagedraw`), a blank line, and its waiting jobs (`pooltab`): no keys.
pub fn page_tables(
    rows: &[Machine],
    waiting: &[Queued],
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let open = |_: &str| true;
    let draw = crate::pagedraw::Draw {
        p,
        w,
        open: &open,
        typing: None,
        fold: hub_core::layout::FOLD_ROWS,
        cursor: None,
        keyed: None,
        at: Default::default(),
    };
    let table =
        hub_core::infra::page::machines_table(rows, &View::default(), now, Some("Machines"));
    let mut out = draw.parts_lines(&[hub_core::view::Part::table(table)]);
    out.push(Line::raw(""));
    let t = DataTable::default();
    let d = Draw {
        t: &t,
        keys: false,
        picks: false,
        more: false,
        p,
        w,
    };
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
        t.draw(i, name, inner, Palette { no_color: true }, w)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn infra() -> Infra {
        crate::board::tests::built(&crate::board::tests::fixture())
    }

    /// Section `name` of the Machines tab as plain text, `t` holding its views.
    fn page(t: &InfraTables, i: &Infra, name: &str, w: usize) -> String {
        crate::board::infra(i, Palette { no_color: true }, 0, w, t, "machines", None)
            .into_iter()
            .find(|s| s.0 == name)
            .map(|(_, ls)| ls.iter().map(plain).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    /// The hosts with a row in a drawn machines table (below Space's, which has one each too).
    fn hosts<'a>(i: &'a Infra, m: &str) -> Vec<&'a str> {
        let m = m.split_once("\nMACHINES (").map_or(m, |x| x.1);
        (i.machines.iter())
            .map(|h| h.host.as_str())
            .filter(|h| m.lines().any(|l| l.starts_with(&format!("{h} "))))
            .collect()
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
        let m = page(&t, &i, "machines", 200);
        assert!(m.contains("\nMACHINES ("), "{m}");
        assert!(
            m.contains("[/ f s S x, c next table]"),
            "the first table has the keys: {m}"
        );
        for h in ["machine", "booked", "running", "next", "up since"] {
            assert!(m.contains(h), "{h}: {m}");
        }
        assert!(!m.contains("governor") && !m.contains("power"), "{m}");
        assert_eq!(hosts(&i, &m).len(), i.machines.len(), "{m}");
        let p = page(&t, &i, "pools", 200);
        assert!(p.starts_with("JOB KINDS (") && !p.contains("[/ f"), "{p}");
        assert!(p.contains("waiting") && p.contains("unity"), "{p}");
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
        let m = page(&t, &i, "machines", 200);
        let busy: Vec<&str> = (i.machines.iter().filter(|m| m.busy > 0))
            .map(|m| m.host.as_str())
            .collect();
        assert_eq!(hosts(&i, &m), busy, "the busy machines alone: {m}");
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
        let m = page(&t, &i, "machines", 200);
        for h in i.machines.iter().filter(|m| m.site != "cloud") {
            assert!(!hosts(&i, &m).contains(&h.host.as_str()), "{}: {m}", h.host);
        }
    }
}
