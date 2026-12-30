//! Infra's five tables' views (Machines: space, machines and pools; Runners: runners and waiting)
//! on the shared data table. Each table keeps its own view; the tables of the inner tab shown take
//! the table keys (`/ f s S x`) one at a time, and `c` passes them to the next. The Machines tab's
//! three, the CI runners and the Waiting table are described by `hub_core::infra::page` and drawn
//! by `pagedraw` (`board::infra`), as agent-web draws them; this file keeps their views and keys.

use hub_core::ci::{Queued, Slot};
use hub_core::infra::Infra;
use hub_core::links::Link;
use hub_core::machines::{Machine, Pool};
use hub_core::table::Row;
use hub_core::workload::HostSpace;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;

use crate::datatable::{DataTable, Took};
use crate::fmt::Palette;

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
}

/// A pool page's machines and waiting jobs (`hub_core::infra::page::pool_page_of`, the Machines
/// and Waiting tables under no view, drawn by `pagedraw`): no keys.
pub fn page_tables(
    rows: &[Machine],
    waiting: &[Queued],
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let secs = hub_core::infra::page::pool_page_of(
        rows,
        waiting,
        &hub_core::infra::page::PoolOpts::default(),
        now,
    );
    let draw = crate::pagedraw::Draw::plain(p, w);
    let mut out = vec![];
    for (i, s) in secs.iter().enumerate() {
        if i > 0 {
            out.push(Line::raw(""));
        }
        out.extend(draw.parts_lines(&s.parts));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;

    fn infra() -> Infra {
        crate::board::tests::built(&crate::board::tests::fixture())
    }

    /// Section `name` of the Machines tab as plain text, `t` holding its views.
    fn page(t: &InfraTables, i: &Infra, name: &str, w: usize) -> String {
        section(t, i, name, "machines", w)
    }

    /// Section `name` as plain text with inner tab `inner` shown, `t` holding its views.
    fn section(t: &InfraTables, i: &Infra, name: &str, inner: &str, w: usize) -> String {
        crate::board::infra(i, Palette { no_color: true }, 0, w, t, inner, None)
            .into_iter()
            .find(|s| s.0 == name)
            .map(|(_, ls)| ls.iter().map(plain).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    /// The CI section's lines on the Runners tab, its pod rows folded.
    fn ci_machines(i: &Infra, w: usize) -> Vec<String> {
        let t = InfraTables::default();
        section(&t, i, "ci", "runners", w)
            .lines()
            .map(String::from)
            .collect()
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
            let rows = ci_machines(&i, width);
            let header = rows.iter().find(|r| r.starts_with("machine ")).unwrap();
            assert!(!header.split_whitespace().any(|c| c == "free"), "{rows:?}");
            assert!(header.contains("taken"), "{rows:?}");
            if width >= 120 {
                assert!(header.contains("real"), "{rows:?}");
            }
            assert!(header.contains("running"), "{rows:?}");
        }
    }

    #[test]
    fn a_ci_machine_that_rebooted_says_so_in_its_state() {
        let mut i = infra();
        let m = i.machines.iter_mut().find(|m| m.carries_ci()).unwrap();
        m.rebooted = Some(hub_core::display::Shown::note("rebooted 5m ago"));
        let host = m.host.clone();
        let rows = ci_machines(&i, 200);
        let row = rows.iter().find(|r| r.starts_with(&host)).unwrap();
        assert!(row.contains(", rebooted 5m ago"), "{rows:?}");
    }

    /// A machine outside the pod pool counts 1 job = 1 unit, mem `-` (its order is hub-core's, tested there).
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
        let rows = ci_machines(&i, 200);
        let row = rows.iter().find(|r| r.starts_with("mac-mini")).unwrap();
        let cells: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(
            cells[..6],
            ["mac-mini", "up", "1", "1", "100%", "-"],
            "{rows:?}"
        );
        assert_eq!(cells[6..], ["-", "1", "[macos]", "platform"], "{rows:?}");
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
        let folded = section(&t, &i, "ci", "runners", 200);
        assert!(
            folded.contains("\n+ 3 jobs running, one per pod  e opens it"),
            "{folded}"
        );
        assert!(!folded.contains("RUNNERS ("), "{folded}");
        let open = InfraTables {
            pods: true,
            ..Default::default()
        };
        let r = section(&open, &i, "ci", "runners", 200);
        assert!(
            r.contains("\n- 3 jobs running, one per pod  e folds it"),
            "{r}"
        );
        assert!(r.contains("RUNNERS (3)") && r.contains("[/ f"), "{r}");
    }

    #[test]
    fn e_opens_and_folds_the_pod_rows_on_the_runners_tab_only() {
        let (mut t, i) = (InfraTables::default(), infra());
        assert!(!t.pods);
        assert_eq!(t.key(Some(&i), "machines", KeyCode::Char('e')), Took::No);
        assert!(!t.pods, "the machines tab has no pod rows to open");
        assert_eq!(t.key(Some(&i), "runners", KeyCode::Char('e')), Took::View);
        assert!(t.pods);
        let r = section(&t, &i, "ci", "runners", 200);
        assert!(r.contains("RUNNERS (3)"), "{r}");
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
