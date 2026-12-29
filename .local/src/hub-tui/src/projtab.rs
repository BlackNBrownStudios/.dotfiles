//! The Projects tab: its inner tabs (`layout` Projects: the list, Sprints, Deliverables, Ladder
//! with Coverage under it; Left/Right switch them, as agent-web's strip), the list one table row per lab project
//! with its open version's progress, built by `hub_core::projects` (the same rows and words as
//! agent-web's), in flight first, on the shared `DataTable`. j/k pick a project, Enter opens its
//! page (`layout::project_page`: its work tabs, then Departments with a chip per department, Rows being tasktab.rs),
//! `d` opens Deliverables (Coverage and the department tabs are coveragetab.rs,
//! Ladder laddertab.rs); in the rows Esc clears the view first and then comes back here, as
//! Backspace does at once. `P` toggles the selected project's focus, the sprint switch; app.rs
//! runs the write. Every project's rows (`open` with None) are the Tasks tab's (`open_rows`).
//! This file reads and writes nothing.

use hub_core::deliverables::{Deliverable, Deliverables};
use hub_core::departments::{self, Coverage};
use hub_core::display::Shown;
use hub_core::layout::{self, Inner};
use hub_core::page::{NeedGroup, Page, System};
use hub_core::projects::{self, Card, Projects, Stats};
use hub_core::releases::Changelog;
use hub_core::session_actions::Runner;
use hub_core::sprint_page::{self, SprintRow};
use hub_core::stages::Ladder;
use hub_core::tasks::Feed;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::{Line, Span};

use crate::datatable::{DataTable, Took};
use crate::fit::{cell, clip_line, wrap, Cell, Table};
use crate::fmt::{dash, rows_beyond, Palette};
use crate::innertabs;
use crate::releases::{self as reltab, PaneRead};
use crate::tasktab::TaskView;

mod sprint;
use sprint::*;

mod overview;
use overview::*;

/// One read of the cards' input that is not the board feed: `notes projects --stats --json`,
/// and the 7-day board flow from the day-log, read here once so a draw never reads it.
#[derive(Debug)]
pub struct Loaded {
    pub stats: Result<Vec<Stats>, String>,
    pub flows: hub_core::board_flow::Flows,
}

pub fn load(runner: &dyn Runner, daylog: &std::path::Path) -> Loaded {
    Loaded {
        stats: projects::stats(runner),
        flows: projects::board_flow(daylog),
    }
}

/// The list's columns, `Card`'s `Row::COLUMNS` in order, so the sort's mark lands on its header.
const HEADER: [&str; 23] = [
    "PROJECT", "STATE", "PROFILE", "STAGE", "VERSION", "PRIO", "INTAKE", "OPEN", "NET7D", "DOING",
    "HOT", "DONE", "7D", "PTS", "PTS7D", "WINDOW", "DUE", "PACE/WK", "RUN", "WAIT", "QUEUED",
    "SHIPPED", "OLDEST",
];

#[derive(Debug)]
pub struct ProjView {
    /// The list's search, chip and sort, and its selected row.
    pub table: DataTable,
    /// A project action awaiting the action table's confirmation.
    pub menu: Option<crate::actmenu::Menu>,
    /// The rows are open (tasktab), for one project or for every project.
    pub open: bool,
    /// A `hub tab projects <name>` that came before its reads: opened when they arrive, unless a
    /// tab change or a key came first.
    pub want: Option<String>,
    /// The opened project's inner tab (`layout::project_page`), Left/Right switch it.
    pub inner: &'static str,
    /// The opened project's department chips (`Card::dept_tabs`): nine for a product, two for infra.
    pub tabs: Vec<&'static str>,
    /// The chip open on its Departments tab, `[` and `]` step it; "" before a project opens.
    pub dept: &'static str,
    /// Overview's Needs you lists each group's items (`F`), not only its head.
    pub needs: bool,
    /// Releases' Legacy fold lists its versions and apps (`F`), not only its count.
    pub legacy: bool,
    /// Overview's selected system row, which Enter opens Deliverables filtered to.
    pub sys: usize,
    /// The Deliverables table's search, chip and sort, and its selected row.
    pub dv: DataTable,
    /// The opened project's Deliverables: its own view, so the list's Deliverables keep theirs.
    pub bv: DataTable,
    /// The Deliverables inner tab is shown (`d`), not the project list.
    pub dfocus: bool,
    /// The Ladder's keys are on its Coverage table (coveragetab.rs, `t`), and that table's view.
    pub cfocus: bool,
    pub cv: DataTable,
    /// The Ladder inner tab is shown (laddertab.rs), its tables' views, and whether the
    /// Requirements table has the keys (`t`) rather than Projects by stage.
    pub lfocus: bool,
    pub lreqs: bool,
    /// The Sprints inner tab is shown (Left/Right only): every project's windows.
    pub sfocus: bool,
    pub lv: DataTable,
    pub rv: DataTable,
    /// The opened project's Sprint tab: which window j/k have selected (open, queued, then
    /// scored, `pickable`), and the window's page once Enter opened it.
    pub ssel: usize,
    pub sprint: Option<SprintOpen>,
    /// The opened project's By area across sprints table, read once per opening in a worker.
    pub across: Option<AcrossRead>,
    /// The opened project's Changelog tab: the version asked for (None is the newest), and its
    /// read. Its own, not the Releases tab's, whose open pane keeps following its selected app.
    pub cl_tag: Option<String>,
    pub cl: PaneRead<Changelog>,
    /// The project page's rows Tasks left (`every`), for Projects to come back to (`back`).
    pub left: Option<TaskView>,
}

/// A project's By area across sprints read (`hub_core::sprint_page::read_across`): asked for
/// `scope` (`<profile>/<project>`), its table `None` until the worker answers.
#[derive(Debug, Default)]
pub struct AcrossRead {
    pub scope: String,
    pub table: Option<sprint_page::Across>,
}

/// One sprint's page as the tab holds it (`hub_core::sprint_page`): read in a worker, so it is
/// `None` until it lands.
#[derive(Debug, Default)]
pub struct SprintOpen {
    pub version: String,
    pub page: Option<Result<sprint_page::Page, String>>,
    pub busy: bool,
    /// The rows' search, chip and sort, and the selected row.
    pub rows: DataTable,
}

impl Default for ProjView {
    fn default() -> ProjView {
        ProjView {
            table: DataTable::default(),
            menu: None,
            open: false,
            want: None,
            inner: OVERVIEW,
            tabs: vec![],
            dept: "",
            needs: false,
            legacy: false,
            sys: 0,
            dv: DataTable::default(),
            bv: DataTable::default(),
            dfocus: false,
            cfocus: false,
            cv: DataTable::default(),
            lfocus: false,
            lreqs: false,
            sfocus: false,
            lv: DataTable::default(),
            rv: DataTable::default(),
            ssel: 0,
            sprint: None,
            across: None,
            cl_tag: None,
            cl: PaneRead::default(),
            left: None,
        }
    }
}

impl ProjView {
    /// The cards the view keeps, in its order.
    pub fn shown<'a>(&self, cards: &'a [Card]) -> Vec<&'a Card> {
        self.table.view.apply(cards)
    }

    /// The selected row of `n`: a re-read can leave the selection past what the view now keeps.
    fn at(&self, n: usize) -> usize {
        self.table.sel.min(n.saturating_sub(1))
    }

    /// The selected project, when the view keeps one.
    pub fn selected<'a>(&self, cards: &'a [Card]) -> Option<&'a Card> {
        let shown = self.shown(cards);
        shown.get(self.at(shown.len())).copied()
    }

    /// Open one project's page on Overview.
    pub fn open(&mut self, tv: &mut TaskView, c: &Card) {
        tv.project = Some((c.profile.clone(), c.project.clone()));
        tv.table.clear();
        tv.said = None;
        self.open = true;
        self.inner = OVERVIEW;
        // The card's tabs as layout's own ids, which the tab bar holds as `&'static str`.
        self.tabs = layout::dept_tab_ids()
            .filter(|id| c.dept_tabs.iter().any(|t| t == id))
            .collect();
        self.dept = self.tabs.first().copied().unwrap_or("");
        self.needs = false;
        self.legacy = false;
        self.sys = 0;
        self.bv = DataTable::default();
        self.ssel = 0;
        self.sprint = None;
        self.across = None;
        self.show_changelog(None);
    }

    /// Ask for one version's changelog (None is the newest): read when the tab next shows.
    pub fn show_changelog(&mut self, tag: Option<String>) {
        self.cl_tag = tag;
        self.cl = PaneRead::default();
    }

    /// The opened project's inner tabs: the work, then Departments when it has a chip.
    pub fn page_tabs(&self) -> Vec<Inner> {
        layout::project_page(&self.tabs)
    }

    /// The department the opened page shows, when its inner tab is Departments.
    pub fn dept(&self) -> Option<&'static str> {
        if self.inner != layout::DEPT_TAB {
            return None;
        }
        self.tabs
            .iter()
            .copied()
            .find(|id| *id == self.dept)
            .or(self.tabs.first().copied())
    }

    /// `[` and `]` step the open department chip, wrapping at the ends.
    fn step_dept(&mut self, back: bool) {
        let to = innertabs::step_of(
            &layout::project_depts(&self.tabs),
            self.dept().unwrap_or(""),
            back,
        );
        if !to.is_empty() {
            self.dept = to;
        }
    }

    /// Every project's rows (Tasks), from a clean view. A project page open on Projects keeps
    /// its rows and inner tab for `back`; the list leaves nothing to come back to.
    pub fn every(&mut self, tv: &mut TaskView) {
        let mut was = std::mem::take(tv);
        tv.running = was.running.take();
        if !(self.open && was.project.is_none()) {
            self.left = self.open.then_some(was);
        }
        self.open = true;
    }

    /// From every project's rows back to Projects: the page `every` left, else the list.
    pub fn back(&mut self, tv: &mut TaskView) {
        let Some(mut page) = self.left.take() else {
            return self.close(tv);
        };
        page.running = tv.running.take();
        *tv = page;
    }

    /// Back to the list, the selection on the row it was on.
    pub fn close(&mut self, tv: &mut TaskView) {
        self.open = false;
        tv.prompt = None;
        tv.said = None;
    }

    /// The tab's own inner tab shown, the list's `layout` id; None with rows open (a project's
    /// page, or every project's on Tasks).
    pub fn top(&self) -> Option<&'static str> {
        Some(match () {
            _ if self.open => return None,
            _ if self.sfocus => SPRINTS,
            _ if self.dfocus => DELIVERABLES,
            _ if self.lfocus => LADDER,
            _ => LIST,
        })
    }

    /// Show the tab's inner tab `id`.
    pub fn set_top(&mut self, tv: &mut TaskView, id: &str) {
        self.sfocus = id == SPRINTS;
        self.dfocus = id == DELIVERABLES;
        self.cfocus = false;
        self.lfocus = id == LADDER;
        self.close(tv);
    }

    /// `hub tab tasks <word>`: every project's rows, on the chip `word` names (`agents`, a flow
    /// target), else searched to it. A row's link opens on the default chip, which lists the row
    /// an `id:=` term names (hub-core `Row::PIN`); any other search spans every owner, as
    /// `Kind::Children`'s `&s=all` does on the web. `table` or no word leaves the rows as they are.
    pub fn open_rows(&mut self, tv: &mut TaskView, word: &str) {
        let q = word.trim();
        if q.is_empty() || q == "table" {
            return;
        }
        self.every(tv);
        let chip = <hub_core::tasks::Row as hub_core::table::Row>::STATES
            .iter()
            .find(|s| s.eq_ignore_ascii_case(q));
        if let Some(chip) = chip {
            tv.table.view.state = chip.to_string();
            return;
        }
        tv.table.view.state = if q.contains("id:=") {
            String::new()
        } else {
            "all".into()
        };
        tv.table.view.q = q.to_string();
    }

    /// Deliverables shows: its own inner tab, or an opened project's (dashboards rule 10: it
    /// reads only then).
    pub fn deliverables_shown(&self) -> bool {
        self.top() == Some(DELIVERABLES) || (self.top().is_none() && self.inner == DELIVERABLES)
    }

    /// Coverage shows: under the Ladder, or an opened product's department or Overview (its
    /// department needs), which one read serves (dashboards rules 8 and 10).
    pub fn coverage_shown(&self) -> bool {
        self.top() == Some(LADDER)
            || (self.top().is_none()
                && (self.dept().is_some() || (self.inner == OVERVIEW && !self.tabs.is_empty())))
    }

    /// The Ladder shows, so it reads (dashboards rule 10).
    pub fn ladder_shown(&self) -> bool {
        self.top() == Some(LADDER)
    }

    /// Left/Right on the tab's own inner tabs; false on an opened project's page, whose are its.
    pub fn step_top(&mut self, tv: &mut TaskView, back: bool) -> bool {
        let Some(on) = self.top() else {
            return false;
        };
        self.set_top(tv, innertabs::step(innertabs::of("projects"), on, back));
        true
    }

    /// The rows are drawn and take the row keys: every project's, or a project's Rows inner tab.
    pub fn rows_shown(&self, tv: &TaskView) -> bool {
        tv.project.is_none() || self.inner == ROWS
    }

    /// The opened project's keys that are not the rows': Left/Right switch the inner tab, and on
    /// Overview j/k pick a system and Enter opens Deliverables filtered to it, `F` lists each
    /// Needs you group's items; on Deliverables the shared table keys, Enter opens Rows searched
    /// to the epic; on Releases `F` lists the Legacy fold. False for a key it does not take.
    pub fn page_key(
        &mut self,
        tv: &mut TaskView,
        k: KeyEvent,
        pg: Option<&Page>,
        feed: Option<&Feed>,
        page: usize,
    ) -> bool {
        if let KeyCode::Left | KeyCode::Right = k.code {
            if self.bv.typing.is_none()
                && self.sprint.as_ref().is_none_or(|s| s.rows.typing.is_none())
            {
                self.inner =
                    innertabs::step_of(&self.page_tabs(), self.inner, k.code == KeyCode::Left);
                return true;
            }
        }
        if let (layout::DEPT_TAB, KeyCode::Char(c @ ('[' | ']'))) = (self.inner, k.code) {
            self.step_dept(c == '[');
            return true;
        }
        if let (CHANGELOG, KeyCode::Char(c @ ('[' | ']'))) = (self.inner, k.code) {
            if let Some(tag) = self.cl.neighbour(if c == '[' { 1 } else { -1 }) {
                self.show_changelog(Some(tag));
            } else if matches!(self.cl.read, Some(Err(_))) {
                // A refused version has no place in the picker: back to the newest.
                self.show_changelog(None);
            }
            return true;
        }
        let Some(pg) = pg else { return false };
        match self.inner {
            OVERVIEW => match k.code {
                KeyCode::Char('F') => self.needs = !self.needs,
                KeyCode::Char('j') | KeyCode::Down => {
                    self.sys = (self.sys + 1).min(pg.systems.len().saturating_sub(1))
                }
                KeyCode::Char('k') | KeyCode::Up => self.sys = self.sys.saturating_sub(1),
                // `no system` has no word to search by: Deliverables opens on every epic.
                KeyCode::Enter => {
                    if let Some(s) = pg.systems.get(self.sys) {
                        self.bv.clear();
                        if !s.id.is_empty() {
                            self.bv.view.q = format!("sys:{}", s.id);
                        }
                        self.inner = DELIVERABLES;
                    }
                }
                _ => return false,
            },
            DELIVERABLES => {
                let rows = self.bv.view.apply(&pg.build.rows);
                if self.bv.key::<Deliverable>(k.code) != Took::No
                    || self.bv.moves(k, rows.len(), page)
                {
                    return true;
                }
                match k.code {
                    KeyCode::Enter => {
                        if let Some(r) = rows.get(self.bv.sel.min(rows.len().saturating_sub(1))) {
                            tv.table.clear();
                            tv.table.view.q = format!("tag:=of/{}", r.id);
                            self.inner = ROWS;
                        }
                    }
                    KeyCode::Esc if !self.bv.is_default() => self.bv.clear(),
                    _ => return false,
                }
            }
            "releases" => match k.code {
                KeyCode::Char('F') => self.legacy = !self.legacy,
                _ => return false,
            },
            SPRINT => return self.sprint_key(tv, k, pg, feed, page),
            _ => return false,
        }
        true
    }

    /// The Sprint tab's keys. On the list: j/k pick a window, Enter opens its page. On a page:
    /// the shared table keys and moves over its rows, `[` and `]` the previous and next
    /// version, Esc clears the view and then closes the page.
    fn sprint_key(
        &mut self,
        tv: &TaskView,
        k: KeyEvent,
        pg: &Page,
        feed: Option<&Feed>,
        page: usize,
    ) -> bool {
        if let Some(so) = self.sprint.as_mut() {
            let n = match &so.page {
                Some(Ok(p)) => so.rows.view.apply(&p.rows).len(),
                _ => 0,
            };
            // The rows hide an empty state chip, so `f` steps over the chips the page has.
            if let (KeyCode::Char('f'), None, Some(Ok(p))) = (k.code, &so.rows.typing, &so.page) {
                so.rows.view.cycle_shown(&p.rows);
                return true;
            }
            if so.rows.key::<SprintRow>(k.code) != Took::No || so.rows.moves(k, n, page) {
                return true;
            }
            let near = |p: &sprint_page::Page, back: bool| {
                let l = if back { &p.prev } else { &p.next };
                l.as_ref().and_then(version_of)
            };
            match (k.code, &so.page) {
                (KeyCode::Char(c @ ('[' | ']')), Some(Ok(p))) => {
                    if let Some(v) = near(p, c == '[') {
                        self.sprint = Some(SprintOpen {
                            version: v,
                            ..Default::default()
                        });
                    }
                }
                (KeyCode::Esc, _) if !so.rows.is_default() => so.rows.clear(),
                (KeyCode::Esc, _) => self.sprint = None,
                _ => return false,
            }
            return true;
        }
        let versions = pickable(tv.project.as_ref(), pg, feed);
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.ssel = (self.ssel + 1).min(versions.len().saturating_sub(1))
            }
            KeyCode::Char('k') | KeyCode::Up => self.ssel = self.ssel.saturating_sub(1),
            KeyCode::Enter => match versions.get(self.ssel.min(versions.len().saturating_sub(1))) {
                Some(v) => {
                    self.sprint = Some(SprintOpen {
                        version: v.clone(),
                        ..Default::default()
                    })
                }
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// `hub tab projects <name>`: the project of that name, whatever the list's view keeps, else
    /// every project's rows searched for it (shown on Tasks). `<name>/<inner>` opens that inner
    /// tab. A bare inner id or section (`sprints`, `deliverables`) is the tab's inner tab, never a
    /// project: one of that name opens as `<profile>/<name>`, as on agent-web.
    pub fn go(&mut self, tv: &mut TaskView, cards: &[Card], name: &str) {
        if let Some(id) = innertabs::named(innertabs::of("projects"), name) {
            self.set_top(tv, id);
            return;
        }
        // `<profile>/<project>/sprint/<version>` (`links::Kind::Sprint`'s `tab_args`): that
        // project's Sprint tab with the window's page open.
        let (name, sprint) = match name.rsplit_once("/sprint/") {
            Some((n, v)) if sprint_page::safe_version(v) => (n, Some(v)),
            _ => (name, None),
        };
        let is_card = |name: &str, c: &Card| {
            c.project.eq_ignore_ascii_case(name)
                || format!("{}/{}", c.profile, c.project).eq_ignore_ascii_case(name)
        };
        // A project named like an inner tab (`bnb/ops`) is the project, not a chip of `bnb`.
        let (name, target) = if cards.iter().any(|c| is_card(name, c)) {
            (name, None)
        } else {
            split_target(name)
        };
        let named = |c: &Card| is_card(name, c);
        match cards.iter().find(|c| named(c)) {
            Some(c) => {
                if let Some(i) = self.shown(cards).iter().position(|s| named(s)) {
                    self.table.sel = i;
                }
                self.open(tv, c);
                // A department the card lacks opens its first chip.
                if let Some((i, chip)) =
                    target.filter(|t| self.page_tabs().iter().any(|p| p.id == t.0))
                {
                    self.inner = i;
                    if let Some(d) = chip.filter(|d| self.tabs.contains(d)) {
                        self.dept = d;
                    }
                }
                if let Some(v) = sprint {
                    self.inner = SPRINT;
                    self.sprint = Some(SprintOpen {
                        version: v.to_string(),
                        ..Default::default()
                    });
                }
            }
            None => {
                self.every(tv);
                tv.table.view.q = name.to_string();
            }
        }
    }

    /// The deliverables the view keeps, in its order.
    pub fn dshown<'a>(&self, d: &'a Deliverables) -> Vec<&'a Deliverable> {
        self.dv.view.apply(&d.rows)
    }

    /// The Deliverables table's keys while it has them: the shared table keys and moves, Enter
    /// opens the selected epic's project on Deliverables with the epic selected, Esc clears the view and
    /// then gives the keys back to the list, as `d` does at once.
    pub fn dkey(
        &mut self,
        tv: &mut TaskView,
        k: KeyEvent,
        cards: &[Card],
        d: &Deliverables,
        page: usize,
    ) -> bool {
        if self.dv.key::<Deliverable>(k.code) != Took::No
            || self.dv.moves(k, self.dshown(d).len(), page)
        {
            return true;
        }
        match k.code {
            KeyCode::Enter => {
                let shown = self.dshown(d);
                let want = shown.get(self.dv.sel.min(shown.len().saturating_sub(1)));
                if let Some(r) = want.filter(|r| cards.iter().any(|c| same(c, r))) {
                    // Deliverables is the same rows scoped to the project, in the same default order,
                    // so the epic's place among its project's rows is its row there: selected by
                    // id, never a search that also matches gm-10 for gm-1.
                    let mine: Vec<Deliverable> = d
                        .rows
                        .iter()
                        .filter(|x| x.profile == r.profile && x.project == r.project)
                        .cloned()
                        .collect();
                    let (key, id) = (r.key(), r.id.clone());
                    self.dfocus = false;
                    self.go(tv, cards, &key);
                    self.inner = DELIVERABLES;
                    let at = self.bv.view.apply(&mine).iter().position(|x| x.id == id);
                    self.bv.sel = at.unwrap_or(0);
                }
            }
            KeyCode::Esc if !self.dv.is_default() => self.dv.clear(),
            KeyCode::Esc | KeyCode::Char('d') => self.dfocus = false,
            _ => return false,
        }
        true
    }

    /// The list's keys; false for one it does not take.
    pub fn key(&mut self, tv: &mut TaskView, k: KeyEvent, cards: &[Card], page: usize) -> bool {
        if self.table.key::<Card>(k.code) != Took::No
            || self.table.moves(k, self.shown(cards).len(), page)
        {
            return true;
        }
        match k.code {
            KeyCode::Enter => {
                if let Some(c) = self.selected(cards) {
                    self.open(tv, c);
                }
            }
            KeyCode::Char('d') => self.dfocus = true,
            KeyCode::Esc if !self.table.is_default() => self.table.clear(),
            _ => return false,
        }
        true
    }
}

/// The card a deliverable's project is.
fn same(c: &Card, r: &Deliverable) -> bool {
    c.profile == r.profile && c.project == r.project
}

/// The warning style when `b`, else none.
fn warn_if(b: bool, p: Palette) -> ratatui::style::Style {
    if b {
        p.warn()
    } else {
        ratatui::style::Style::default()
    }
}

const LIST: &str = "list";
const SPRINTS: &str = "sprints";
const SPRINT: &str = "sprint";
pub(crate) const CHANGELOG: &str = "changelog";
const DELIVERABLES: &str = "deliverables";
const LADDER: &str = "ladder";

/// The strip over the tab's inner tabs, each with its total once read: Sprints the feed's sprint
/// rows, and Deliverables its epics as of its last read: it
/// reads only while it shows, so its count waits for the first visit and then stays at that
/// read until the next. Ladder counts its failing projects, as agent-web's does.
pub fn top_strip(
    feed: Option<&Feed>,
    dl: Option<&Result<Deliverables, String>>,
    ladder: Option<&Ladder>,
    on: &str,
    p: Palette,
    w: usize,
) -> Line<'static> {
    let total = |i: &layout::Inner| match i.id {
        SPRINTS => feed.map(|f| {
            f.sprint_rows(None, chrono::Local::now().naive_local())
                .len()
        }),
        DELIVERABLES => dl.and_then(|d| d.as_ref().ok()).map(|d| d.rows.len()),
        LADDER => ladder.map(|l| l.failing),
        _ => None,
    };
    innertabs::strip_totals(innertabs::of("projects").inner, on, total, p, w)
}

const OVERVIEW: &str = "overview";
const ROWS: &str = "rows";

/// A `hub tab projects` word split into the project and the inner tab it names, with the chip on
/// Departments (`layout::project_target`): `<name>/<inner>`, `<name>/departments/<dept>`, or an
/// old department id such as `<name>/legal`. A tail that names no inner tab stays in the name.
fn split_target(word: &str) -> (&str, Option<(&'static str, Option<&'static str>)>) {
    let chip = word.rsplit_once('/').and_then(|(rest, c)| {
        let (n, t) = rest.rsplit_once('/')?;
        t.eq_ignore_ascii_case(layout::DEPT_TAB).then_some((n, c))
    });
    if let Some((n, _)) = chip {
        if let Some((i, d)) = layout::project_target(&word[n.len() + 1..]) {
            return (n, Some((i.id, d)));
        }
    }
    match word.rsplit_once('/') {
        Some((n, i)) => {
            layout::project_target(i).map_or((word, None), |(i, d)| (n, Some((i.id, d))))
        }
        None => (word, None),
    }
}

const BAR: usize = 20;

/// `[#######.............]`, the release window's delivered share of its committed rows.
fn bar(share: u32, p: Palette) -> Vec<Span<'static>> {
    let (on, off) = crate::fmt::bar(Some(share), None, BAR);
    vec![
        Span::raw("["),
        Span::styled(on, p.good()),
        Span::styled(off, p.dim()),
        Span::raw("]"),
    ]
}

/// `text` word-wrapped to `w` under a `lead` label, continuation lines indented to match.
pub(crate) fn wrapped(
    lead: &str,
    text: &str,
    style: ratatui::style::Style,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    // A line that fits keeps its own spacing: the epic lines' columns are two spaces apart.
    let lines = if w == 0 || lead.len() + text.len() <= w {
        vec![text.to_string()]
    } else {
        let words: Vec<&str> = text.split_whitespace().collect();
        wrap(&words, " ", w.saturating_sub(lead.len()).max(10))
    };
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let head = if i == 0 {
                Span::styled(lead.to_string(), p.dim())
            } else {
                Span::raw(" ".repeat(lead.len()))
            };
            Line::from(vec![head, Span::styled(l, style)])
        })
        .collect()
}

/// A project state's hue (`projects::state_level`): plain for `flow`, which is active and
/// warns of nothing, grey for `parked`.
fn state_style(c: &Card, p: Palette) -> ratatui::style::Style {
    if c.state == projects::FLOW {
        return ratatui::style::Style::default();
    }
    projects::state_level(&c.state).map_or_else(|| p.dim(), |l| crate::releases::level(l, p))
}

/// The opened card's first line, a breadcrumb: `Projects > name`, its state in its hue (none
/// while the queue is unread), then profile, stage, priority.
fn head(c: &Card, p: Palette, w: usize) -> Line<'static> {
    let spans = vec![
        Span::styled("Projects > ", p.dim()),
        Span::styled(c.project.clone(), p.head()),
        Span::styled(
            if c.state.is_empty() {
                String::new()
            } else {
                format!("  {}", c.state)
            },
            state_style(c, p),
        ),
        Span::styled(format!("  {}, {}", c.profile, c.stage), p.dim()),
        Span::styled(
            if c.prio.is_empty() {
                String::new()
            } else {
                format!(", prio {}", c.prio)
            },
            if c.prio == "focus" { p.head() } else { p.dim() },
        ),
        Span::styled(
            if c.intake == "paused" {
                ", intake paused"
            } else {
                ""
            },
            p.dim(),
        ),
    ];
    clip_line(Line::from(spans), w)
}

/// The window's bar and the open version's numbers, wrapped under the bar when they do not fit
/// beside it. With no window there is no bar, only the words, which say `no window`.
fn bar_lines(c: &Card, p: Palette, w: usize) -> Vec<Line<'static>> {
    let numbers = projects::summary(c).join(", ");
    let Some(share) = projects::window_share(c) else {
        return wrapped("  ", &numbers, Default::default(), p, w);
    };
    let mut b = vec![Span::raw("  ")];
    b.extend(bar(share, p));
    if w == 0 || BAR + 5 + numbers.len() <= w {
        b.push(Span::raw(format!("  {numbers}")));
        vec![Line::from(b)]
    } else {
        let mut out = vec![Line::from(b)];
        out.extend(wrapped("  ", &numbers, Default::default(), p, w));
        out
    }
}

/// A section's head: `TITLE  what it holds`, then its keys dim.
pub(crate) fn sec_head(title: &str, says: &str, keys: &str, p: Palette, w: usize) -> Line<'static> {
    clip_line(
        Line::from(vec![
            Span::styled(title.to_string(), p.head()),
            Span::styled(format!("  {says}"), p.dim()),
            Span::styled(keys.to_string(), p.dim()),
        ]),
        w,
    )
}

/// The systems table's columns, agent-web's `P_SYS_HEAD`.
const SYS_HEADER: [&str; 8] = [
    "SYSTEM",
    "DONE",
    "FEATURES",
    "STANDARD",
    "OPEN ROWS",
    "BEHIND",
    "CRITERIA",
    "CURRENT WAVE",
];

/// One system's cells, the same words as agent-web's systems row.
fn sys_row(s: &System, p: Palette) -> Vec<Cell> {
    let n = |v: usize| {
        if v == 0 {
            "-".to_string()
        } else {
            v.to_string()
        }
    };
    let wave = s.wave.as_ref().map_or("-".to_string(), |v| {
        let mut t = v.title.text().to_string();
        if let Some(pc) = v.percent {
            t += &format!(" {pc}%");
        }
        if v.more > 0 {
            t += &format!(" +{}", v.more);
        }
        t
    });
    vec![
        if s.id.is_empty() {
            "no system".to_string()
        } else {
            s.id.clone()
        }
        .into(),
        s.percent
            .map_or("-".to_string(), |pc| format!("{pc}%"))
            .into(),
        if s.features == 0 {
            "-".to_string()
        } else {
            format!("{} of {}", s.features_done, s.features)
        }
        .into(),
        n(s.standing).into(),
        n(s.open_rows as usize).into(),
        cell(n(s.behind), warn_if(s.behind > 0, p)),
        match (s.criteria_met, s.criteria_total) {
            (Some(m), Some(t)) => format!("{m} of {t}"),
            _ => "-".to_string(),
        }
        .into(),
        wave.into(),
    ]
}

/// The version a sprint link names (`<profile>/<project>/<version>`).
fn version_of(l: &hub_core::links::Link) -> Option<String> {
    let hub_core::links::Link::To(_, id) = l else {
        return None;
    };
    id.rsplit('/').next().map(str::to_string)
}

/// A project's open and its queued windows, from the board feed.
fn windows(
    feed: Option<&Feed>,
    project: Option<&(String, String)>,
) -> (
    Vec<hub_core::tasks::SprintRow>,
    Vec<hub_core::tasks::SprintRow>,
) {
    match (feed, project) {
        (Some(f), Some((profile, name))) => f
            .sprint_rows(Some((profile, name)), chrono::Local::now().naive_local())
            .into_iter()
            .partition(|r| !r.queued),
        _ => (vec![], vec![]),
    }
}

/// The versions j/k pick on a project's Sprint tab, in the order it draws them: the open
/// window, the queued ones, then the scored past, newest first.
fn pickable(project: Option<&(String, String)>, pg: &Page, feed: Option<&Feed>) -> Vec<String> {
    let (open, queued) = windows(feed, project);
    let mut out: Vec<String> = open.into_iter().chain(queued).map(|r| r.version).collect();
    for s in &pg.sprint_past {
        if !out.contains(&s.window.version) {
            out.push(s.window.version.clone());
        }
    }
    out
}

/// A sprint field's text, a dash where it is unset.
fn opt_dash(o: &Option<String>) -> String {
    o.clone().unwrap_or_else(|| "-".into())
}

/// The number beside an inner tab: Needs you's items on Overview, failing checks on Stage, a
/// department chip's needs that are not ok, and on Departments those of every chip (`tabs`).
fn inner_count(
    pg: Option<&Page>,
    prod: Option<&departments::Product>,
    tabs: &[&str],
    id: &str,
) -> usize {
    if id == layout::DEPT_TAB {
        return tabs.iter().map(|t| inner_count(pg, prod, &[], t)).sum();
    }
    if let Some(d) = prod.and_then(|pr| pr.dept(id)) {
        return d.open_needs();
    }
    let Some(pg) = pg else { return 0 };
    match id {
        OVERVIEW => pg.overview_needs(prod),
        "stage" => pg.gate.as_ref().map_or(0, |g| g.fail as usize),
        _ => 0,
    }
}

/// The opened project, as agent-web's project page: a breadcrumb head (the card, its goal, the
/// Flow line, releases, checks, alerts and the next stage), the inner tab strip
/// (`layout::project_page`, with the department chips under it on Departments), then the inner tab
/// shown; Rows draws nothing here, the app puts the rows under it. Task lines are never drawn:
/// they are Rows. `page` and `cov` are None while they are read. Returns the line the selection
/// is on, for the app to keep in view.
pub fn open_lines(
    c: &Card,
    page: Option<&Page>,
    cov: Option<&Coverage>,
    feed: Option<&Feed>,
    pv: &ProjView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let key = format!("{}/{}", c.profile, c.project);
    let prod = cov.and_then(|cv| cv.product(&key));
    let mut out = vec![head(c, p, w)];
    out.extend(bar_lines(c, p, w));
    let (goal, style) = if c.goal.is_empty() {
        ("no goal set", p.dim())
    } else {
        (c.goal.full(), Default::default())
    };
    out.extend(wrapped("  goal     ", goal, style, p, w));
    for v in &c.versions {
        let words = projects::version_words(v);
        out.extend(wrapped("  epics    ", &words, Default::default(), p, w));
    }
    if let Some(pg) = page {
        if let Some(f) = &pg.flow_line {
            out.extend(wrapped("  flow     ", f.full(), Default::default(), p, w));
        }
        if let Some(b) = &pg.releases {
            out.extend(wrapped(
                "  releases ",
                &format!("{} (R opens)", b.says.full()),
                crate::releases::alert(b.level, p),
                p,
                w,
            ));
        }
        if let Some(b) = &pg.checks {
            out.extend(wrapped(
                "  checks   ",
                &format!("{} (R opens)", b.says.full()),
                crate::releases::alert(b.level, p),
                p,
                w,
            ));
        }
        if let Some(b) = &pg.alerts {
            out.extend(wrapped(
                "  alerts   ",
                &format!("{} (A opens)", b.says.full()),
                crate::releases::alert(b.level, p),
                p,
                w,
            ));
        }
        let failing = pg.gate.as_ref().is_some_and(|g| g.fail > 0);
        out.extend(wrapped(
            "  next     ",
            pg.next_says.full(),
            warn_if(failing, p),
            p,
            w,
        ));
        for e in &pg.errors {
            out.extend(wrapped("  ", e.full(), p.warn(), p, w));
        }
    }
    out.push(Line::raw(""));
    out.extend(innertabs::strip_flow(
        &pv.page_tabs(),
        pv.inner,
        |i| inner_count(page, prod, &pv.tabs, i.id),
        innertabs::HINT,
        p,
        w,
    ));
    if let Some(d) = pv.dept() {
        out.extend(innertabs::strip_flow(
            &layout::project_depts(&pv.tabs),
            d,
            |i| inner_count(page, prod, &pv.tabs, i.id),
            "  [ ] switch",
            p,
            w,
        ));
    }
    out.push(Line::raw(""));
    if pv.inner == ROWS {
        return (out, None);
    }
    if let Some(id) = pv.dept() {
        out.extend(crate::coveragetab::dept(cov, &key, id, p, w));
        return (out, None);
    }
    if pv.inner == CHANGELOG {
        out.extend(reltab::changelog_lines(pv.cl.read.as_ref(), p, w));
        return (out, None);
    }
    let Some(pg) = page else {
        out.push(Line::styled("  reading the page...", p.dim()));
        // The note is the card's own, so it shows before the page is read.
        if pv.inner == OVERVIEW {
            out.extend(folded_note(c, p, w));
        }
        return (out, None);
    };
    let top = out.len();
    let (body, at) = match pv.inner {
        OVERVIEW => {
            let (mut body, at) =
                overview(c, pg, prod, dept_note(pv, cov, &key).as_deref(), pv, p, w);
            body.extend(folded_note(c, p, w));
            (body, at)
        }
        DELIVERABLES => deliverables(
            Some(Ok(&pg.build)),
            &pv.bv,
            true,
            "  Enter opens the epic's rows",
            p,
            w,
        ),
        SPRINT => sprint(c, pg, feed, pv, p, w),
        "releases" => (releases(pg, pv, p, w), None),
        "stage" => (stage(pg, p, w), None),
        "knowledge" => (knowledge(pg, p, w), None),
        _ => (activity(c, pg, p, w), None),
    };
    out.extend(body);
    (out, at.map(|a| a + top))
}

/// The Agent note folded to one line after a blank one: the card's last part, which Activity opens.
fn folded_note(c: &Card, p: Palette, w: usize) -> Vec<Line<'static>> {
    let line = format!("  {}", projects::note_line(c, w.saturating_sub(2)));
    vec![Line::raw(""), clip_line(Line::styled(line, p.dim()), w)]
}

/// One line of the list: `Card`'s columns, a blank word as `-`.
fn row(c: &Card, p: Palette) -> Vec<Cell> {
    let lit = |n: usize, on| {
        let style = if n > 0 { on } else { p.dim() };
        cell(n.to_string(), style)
    };
    vec![
        c.project.clone().into(),
        cell(dash(&*c.state), state_style(c, p)),
        c.profile.clone().into(),
        dash(&c.stage).into(),
        dash(c.version.as_deref().unwrap_or_default()).into(),
        cell(
            dash(&c.prio),
            if c.prio == "focus" { p.head() } else { p.dim() },
        ),
        cell(
            dash(if c.intake == "paused" { "paused" } else { "" }),
            if c.intake == "paused" {
                p.warn()
            } else {
                p.dim()
            },
        ),
        c.progress.open.to_string().into(),
        cell(projects::net_cell(c), warn_if(c.growing(), p)),
        c.doing.to_string().into(),
        lit(c.hot, p.warn()),
        c.progress.done.to_string().into(),
        c.progress.closed_7d.to_string().into(),
        c.progress.done_weight.to_string().into(),
        c.progress.closed_weight_7d.to_string().into(),
        projects::window_cell(c).into(),
        projects::due_cell(c).into(),
        format!("{:.1}", projects::throughput::pace(c.progress.closed_28d)).into(),
        lit(c.running.len(), p.good()),
        lit(c.waiting, p.warn()),
        c.queued.to_string().into(),
        lit(c.today.shipped, p.good()),
        projects::wait_word(c.oldest_ready_min).into(),
    ]
}

/// How many deliverables show at once; the rest scroll under the selection once `d` has the keys.
const DELIVERABLE_ROWS: usize = 12;

const DHEADER: [&str; 10] = [
    "PROJECT", "EPIC", "SYS", "STEP", "BRIEF", "PLAN", "DONE", "PRS", "ETA", "TRACK",
];

/// The coverage line: the count, the projects with no feature epic when some lack one, the legend.
fn coverage_words(d: &Deliverables) -> String {
    let none = d.no_epic_says.as_ref();
    let none = none.map_or(String::new(), |l| format!("; {}", l.full()));
    format!("{}{none}; {}", d.coverage_says, d.legend)
}

/// The Deliverables section: its head, the chips, the table, the coverage line, a blank line;
/// and the line the selected row is on when `d` has the keys. A failed read says so, never an
/// empty table.
fn deliverables(
    dl: Option<Result<&Deliverables, &str>>,
    dv: &DataTable,
    focus: bool,
    hint: &str,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let head = |says: &str, hint: &str| {
        clip_line(
            Line::from(vec![
                Span::styled(says.to_string(), p.head()),
                Span::styled(hint.to_string(), p.dim()),
            ]),
            w,
        )
    };
    let mut out = vec![];
    let mut at = None;
    match dl {
        None => out.push(head("Deliverables", "  reading fleet-bench epics")),
        Some(Err(e)) => {
            out.push(head("Deliverables", ""));
            out.extend(wrapped("", e, p.warn(), p, w));
        }
        Some(Ok(d)) => {
            out.push(head(d.says.text(), hint));
            out.push(clip_line(Line::from(dv.status(&d.rows, p)), w));
            let shown = dv.view.apply(&d.rows);
            if shown.is_empty() {
                let none = if d.rows.is_empty() {
                    "No open feature epics."
                } else {
                    "No deliverable matches."
                };
                out.push(Line::styled(none, p.dim()));
            } else {
                let sel = dv.sel.min(shown.len() - 1);
                let top = if focus {
                    (sel + 1).saturating_sub(DELIVERABLE_ROWS)
                } else {
                    0
                };
                let seen: Vec<&&Deliverable> =
                    shown.iter().skip(top).take(DELIVERABLE_ROWS).collect();
                let mut t = Table {
                    header: DHEADER.to_vec(),
                    rows: seen.iter().map(|r| drow(r, p)).collect(),
                    keep: vec![1, 0, 9, 6, 8, 2, 3, 5, 4, 7],
                    right: vec![5, 6, 7, 8],
                    cap: vec![(0, 16), (1, 44)],
                    mark: dv.mark::<Deliverable>(),
                    ..Default::default()
                }
                .fit(w, p.head());
                if focus {
                    if let Some(l) = t.get_mut(sel - top + 1) {
                        l.style = p.sel();
                        at = Some(out.len() + sel - top + 1);
                    }
                }
                out.append(&mut t);
                let (before, after) = (top, shown.len() - top - seen.len());
                out.extend(rows_beyond(before, after, p));
            }
            out.push(clip_line(Line::styled(coverage_words(d), p.dim()), w));
        }
    }
    out.push(Line::raw(""));
    (out, at)
}

/// One deliverable's cells, the same words as agent-web's row.
fn drow(r: &Deliverable, p: Palette) -> Vec<Cell> {
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    vec![
        r.project.clone().into(),
        r.title.text().into(),
        dash(&r.system).into(),
        dash(&r.chain_step).into(),
        r.brief_says.text().into(),
        dash(r.plan_says.text()).into(),
        r.done_says.text().into(),
        r.prs.to_string().into(),
        dash(&r.eta_day).into(),
        cell(dash(&r.track), warn_if(r.track == "behind", p)),
    ]
}

/// The strip, then the list or Deliverables, and the line the selected row is on (the app keeps
/// it in view).
#[allow(clippy::too_many_arguments)]
pub fn page(
    pr: &Projects,
    feed: Option<&Feed>,
    dl: Option<&Result<Deliverables, String>>,
    cov: Option<&Coverage>,
    ladder: Option<&Ladder>,
    pv: &ProjView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let on = if pv.sfocus {
        SPRINTS
    } else if pv.dfocus {
        DELIVERABLES
    } else if pv.lfocus {
        LADDER
    } else {
        LIST
    };
    let mut out = vec![top_strip(feed, dl, ladder, on, p, w), Line::raw("")];
    let (mut body, at) = if pv.sfocus {
        (sprints(pr, feed, p, w), None)
    } else if pv.lfocus {
        let (mut l, lat) = crate::laddertab::page(ladder, pv, p, w);
        let (mut c, cat) = crate::coveragetab::page(cov, pv, p, w);
        let at = if pv.cfocus {
            cat.map(|a| a + l.len())
        } else {
            lat
        };
        l.append(&mut c);
        (l, at)
    } else if pv.dfocus {
        let dl = dl.map(|r| r.as_ref().map_err(String::as_str));
        let hint = "  Enter opens the epic's project, Esc back";
        deliverables(dl, &pv.dv, true, hint, p, w)
    } else {
        list(pr, pv, p, w)
    };
    let at = at.map(|a| a + out.len());
    out.append(&mut body);
    (out, at)
}

/// The project list, the strip's first inner tab.
fn list(pr: &Projects, pv: &ProjView, p: Palette, w: usize) -> (Vec<Line<'static>>, Option<usize>) {
    let shown = pv.shown(&pr.cards);
    let total = pr.cards.len();
    let count = if shown.len() == total {
        total.to_string()
    } else {
        format!("{} of {total}", shown.len())
    };
    let flying = pv
        .table
        .view
        .states(&pr.cards)
        .iter()
        .find(|c| c.state == "in flight")
        .map_or(0, |c| c.n);
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled("PROJECTS", p.head()),
            Span::styled(
                format!(
                    "  {count} projects, {flying} in flight; window is delivered of committed rows, due is days to its due day"
                ),
                p.dim(),
            ),
        ]),
        w,
    )];
    for e in &pr.errors {
        out.extend(wrapped("", e.full(), p.warn(), p, w));
    }
    out.push(clip_line(Line::from(pv.table.status(&pr.cards, p)), w));
    out.push(Line::raw(""));
    let mut at = None;
    if shown.is_empty() {
        let none = if total > 0 {
            "No project matches."
        } else {
            "No projects."
        };
        out.push(Line::styled(none, p.dim()));
    } else {
        let (mut t, starts) = Table {
            header: HEADER.to_vec(),
            rows: shown.iter().map(|c| row(c, p)).collect(),
            keep: vec![
                0, 1, 15, 18, 19, 20, 10, 22, 7, 8, 3, 17, 21, 9, 11, 13, 14, 12, 16, 4, 5, 2, 6,
            ],
            right: (7..HEADER.len()).collect(),
            mark: pv.table.mark::<Card>(),
            ..Default::default()
        }
        .fit_wrapped(w, p.head());
        if let Some(&start) = starts.get(pv.at(shown.len())) {
            t[start].style = p.sel();
            at = Some(out.len() + start);
        }
        out.append(&mut t);
    }
    if !pr.unlinked.is_empty() {
        out.push(Line::raw(""));
        out.push(clip_line(
            Line::from(vec![
                Span::styled("NOT ON A CARD", p.head()),
                Span::styled(
                    format!(
                        "  {} active queue items no project claims (no board origin, and their repo is not one lab project's)",
                        pr.unlinked.len()
                    ),
                    p.dim(),
                ),
            ]),
            w,
        ));
        for u in &pr.unlinked {
            out.extend(wrapped("  ", u.full(), p.dim(), p, w));
        }
    }
    (out, at)
}

#[cfg(test)]
pub(crate) mod tests;
