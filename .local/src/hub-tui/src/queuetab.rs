//! The Flow tab: agent-queue's items as one table on the shared data-table component, the
//! Infra Jobs style, read through `hub_core::queue`, the same reader and the same `QueueRow` as
//! agent-web's Flow tab. Its sections are `flow` (the pipeline line, `flowline`), `table` and `candidates`.
//! `/ f s S x` are the shared table's keys; j/k pick a row (a done one too), Enter opens its
//! detail, where `l` marks each record it names in turn (`Item::links`: session, project, row,
//! each PR and its CI runs) and Enter on a marked one opens it; `+`/`-` move an active item's
//! priority one step. Below the table the Candidates fold (`hub_core::queue::candidates`, the
//! snapshot each `fleet-dispatch run` writes, `as of` its time): `C` opens it, j/k carry on into
//! its rows, and `p` starts the selected one through the Projects tab's Start (`fleet-dispatch
//! promote`). Under it the Inbox fold (`hub_core::intake_review`, agent-web's `#flow/inbox`): `I`
//! opens it, as picking the rail's inbox does, j/k carry on into its lines and `m` marks a kept
//! answer approved for Apply. `a` opens the action menu (`actmenu`, built by `acts`) on whatever is
//! selected, `c` opens it at an item's Cancel, and `H` opens the picked rail stage's hold switch.
//! Every write goes through hub-core.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use hub_core::flow::Rail;
use hub_core::intake_review::{self, Review};
use hub_core::item_history::History;
use hub_core::links::Link;
use hub_core::queue::{Candidate, Candidates, Item, Queue, QueueRow, State};
use hub_core::tasks::Write;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::{Line, Span};

use crate::actmenu::{self, Menu};
use crate::datatable::{DataTable, Took};
use crate::fit::{cell, clip_line, Table};
use crate::flowline::{self, LineView};
use crate::fmt::{clock, heading, Palette};
use agent_core::fmt::{counted, dur_min, usd};

pub mod acts;
mod cells;
mod inbox;
use cells::{row, HEADER};

/// What a key on the Flow tab asks the app to do.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Not one of the tab's own keys.
    Pass,
    /// Handled here: a move, a menu key, a refusal.
    Done,
    /// Open the action menu on the selection; Some opens it at that table row's confirm (`c`).
    Menu(Option<&'static str>),
    /// Open the picked rail stage's switch (`H`).
    Switch,
    /// Run what the open menu took: its status-line label and the write.
    Run(String, actmenu::Run),
    Bump(String, &'static str),
    /// Start a candidate: its label and the board write.
    Promote(String, Write),
    /// Open a record the item names.
    Follow(Link),
}

pub struct QueueView {
    /// The shared table's view (query, state chip, sort) and its selection, an index into the
    /// drawn rows, then into the candidates the open fold shows.
    pub table: DataTable,
    /// The selected row's detail replaces the table.
    pub detail: bool,
    /// The detail's marked link (`l`): the item it was marked on and an index into its `links`;
    /// Enter opens it. A refresh that puts another item under the selection drops the mark.
    pub link: Option<(String, usize)>,
    pub cands_open: bool,
    /// The state words' meanings (`Row::LEGEND`) under the chips, shown while `?` holds them open.
    pub legend: bool,
    /// The step and problem picked on the pipeline line.
    pub line: LineView,
    /// The open action menu; while it is open every key is its.
    pub menu: Option<Menu>,
    /// The Inbox fold is open; it starts shut, and picking the rail's inbox opens it.
    pub inbox_open: bool,
    /// The inbox read (`hub_core::intake_review`), None until the open fold has read it.
    pub inbox: Option<Review>,
    /// The kept answers' hashes marked approved (`m`), which Apply files.
    pub approved: BTreeSet<String>,
    /// The inbox read's gate: one at a time, and one more if asked during it.
    pub inbox_read: crate::app::Read,
    /// The rail picked a link with a panel (intake or dispatch, `flowgates::PANELS`): its key, and
    /// its panel draws under the rail.
    pub gates_open: Option<&'static str>,
    /// The open panel's read, None until it has read it.
    pub gates: Option<crate::flowgates::Gates>,
    /// The panel read's gate.
    pub gates_read: crate::app::Read,
    /// The action now running, as "cancel <slug>".
    pub running: Option<String>,
    /// The last action's answer: agent-queue's output, or why it failed.
    pub said: Option<Result<String, String>>,
    /// The open detail's history (hub-core item_history): the slug asked for and its read, None
    /// while it reads. A shut detail drops it, so a reopen reads afresh.
    pub history: Option<(String, Option<Result<History, String>>)>,
}

/// `now` (unix seconds) as the time the rows are measured at.
fn at(now: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(now, 0).unwrap_or_default()
}

impl Default for QueueView {
    /// The candidates start open (dashboards rule 4).
    fn default() -> QueueView {
        QueueView {
            table: DataTable::default(),
            detail: false,
            link: None,
            cands_open: true,
            legend: false,
            line: LineView::default(),
            menu: None,
            inbox_open: false,
            inbox: None,
            approved: BTreeSet::new(),
            inbox_read: Default::default(),
            gates_open: None,
            gates: None,
            gates_read: Default::default(),
            running: None,
            said: None,
            history: None,
        }
    }
}

impl QueueView {
    /// A request for the tab (`hub --tab "queue running"`): an old section id (`next`, `pr`,
    /// `stuck`) or a state chip (`ready`, `on a PR`) opens the table on that chip, `candidates`
    /// opens that fold, `gates` and `controls` pick intake and dispatch on the rail and open their
    /// panel, `flow`, `state`,
    /// `table` and `inbox` (agent-web's section, which the rail names) are the page as it is, and any other word is
    /// the query, over every row (a slug names a done item as often as a live one). The table
    /// starts from its own view.
    pub fn open(&mut self, query: &str) {
        let q = query.trim();
        self.table.clear();
        self.detail = false;
        let chip = hub_core::queue::section_chip(q).or_else(|| {
            <QueueRow as hub_core::table::Row>::STATES
                .iter()
                .copied()
                .find(|s| s.eq_ignore_ascii_case(q))
        });
        let panel = crate::flowgates::link_of(q);
        match chip {
            _ if q.is_empty() => {}
            Some(chip) => self.table.view.state = chip.into(),
            None if q.eq_ignore_ascii_case("candidates") => self.cands_open = true,
            None if q.eq_ignore_ascii_case(hub_core::flow::INBOX_TABLE) => self.inbox_open = true,
            None if panel.is_some() => {
                self.line.pick(panel.unwrap_or_default());
                if self.gates_open != panel {
                    self.gates = None;
                }
                self.gates_open = panel;
            }
            None if ["flow", "state", "table"]
                .iter()
                .any(|s| q.eq_ignore_ascii_case(s)) => {}
            None => {
                self.table.view.q = q.into();
                self.table.view.state = "all".into();
            }
        }
    }

    /// The rail picked `e`, as a click on the web's rail does: a state the one table lists opens
    /// the table on its chip, the backlog opens the candidates, the inbox opens its fold, any
    /// other entry leaves them; intake and dispatch open their panel, and any other entry shuts it.
    pub fn follow(&mut self, e: hub_core::flow::Pick<'_>) {
        // A shut or changed panel drops its read, so the next pick reads afresh, as the web's does.
        let open = match e {
            hub_core::flow::Pick::Link(l) => crate::flowgates::panel(&l.key),
            _ => None,
        };
        if open != self.gates_open {
            self.gates = None;
        }
        self.gates_open = open;
        let hub_core::flow::Pick::Node(n) = e else {
            return;
        };
        match n.table.as_ref().filter(|t| t.tab == "flow") {
            Some(t) if t.section == hub_core::flow::STATE_TABLE && !t.state.is_empty() => {
                // A new chip is a new view: the selection goes to its top, as `f` puts it. Running's
                // waiting part is this table's `needs you` chip, the rows waiting on the human.
                let chip = if t.only == "waiting" {
                    "needs you"
                } else {
                    t.state
                };
                self.table.view.state = chip.into();
                (self.table.sel, self.table.top) = (0, 0);
            }
            Some(t) if t.section == "candidates" => self.cands_open = true,
            Some(t) if t.section == hub_core::flow::INBOX_TABLE => self.inbox_open = true,
            _ => {}
        }
    }

    /// The rows the table holds, from every row in the table's own order: every one the view
    /// keeps, one line each, so j/k reaches every row; `page` formats only those on screen.
    fn drawn<'a>(&self, all: &[QueueRow<'a>]) -> Vec<QueueRow<'a>> {
        self.table.view.apply(all).into_iter().copied().collect()
    }

    pub fn shown<'a>(&self, q: &'a Queue, now: i64) -> Vec<QueueRow<'a>> {
        self.drawn(&q.rows(at(now)))
    }

    pub fn selected<'a>(&self, q: &'a Queue, now: i64) -> Option<&'a Item> {
        self.shown(q, now).get(self.table.sel).map(|r| r.item)
    }

    /// The slug whose history the open detail wants read, once per item; with no detail open the
    /// last read is dropped.
    pub fn wants_history(&mut self, q: Option<&Queue>, now: i64) -> Option<String> {
        let slug = q
            .filter(|_| self.detail)
            .and_then(|q| self.selected(q, now))
            .map(|i| i.slug.clone());
        let Some(slug) = slug else {
            self.history = None;
            return None;
        };
        if self.history.as_ref().is_some_and(|(s, _)| *s == slug) {
            return None;
        }
        self.history = Some((slug.clone(), None));
        Some(slug)
    }

    /// A history read; one for an item left since is dropped.
    pub fn read_history(&mut self, slug: String, h: Result<History, String>) {
        if let Some((s, read)) = &mut self.history {
            if *s == slug {
                *read = Some(h);
            }
        }
    }

    /// The candidates the fold lists: none while it is shut.
    pub fn shown_cands<'a>(&self, c: &'a [Candidate]) -> &'a [Candidate] {
        if self.cands_open {
            c
        } else {
            &[]
        }
    }

    pub fn selected_cand<'a>(
        &self,
        q: &Queue,
        c: &'a [Candidate],
        now: i64,
    ) -> Option<&'a Candidate> {
        let i = self.table.sel.checked_sub(self.shown(q, now).len())?;
        self.shown_cands(c).get(i)
    }

    /// The inbox lines the fold lists: none while it is shut or unread.
    pub fn shown_inbox(&self) -> &[intake_review::Line] {
        match &self.inbox {
            Some(r) if self.inbox_open => &r.lines,
            _ => &[],
        }
    }

    pub fn selected_line(
        &self,
        q: &Queue,
        c: &[Candidate],
        now: i64,
    ) -> Option<&intake_review::Line> {
        let above = self.shown(q, now).len() + self.shown_cands(c).len();
        self.shown_inbox().get(self.table.sel.checked_sub(above)?)
    }

    /// Whether the open fold wants a read: it is open and holds none.
    pub fn wants_inbox(&self) -> bool {
        self.inbox_open && self.inbox.is_none()
    }

    /// Whether the open link panel wants a read: one is open and holds none.
    pub fn wants_gates(&self) -> bool {
        self.gates_open.is_some() && self.gates.is_none()
    }

    /// An inbox read; an approval whose line has gone, or whose answer changed, goes with it.
    pub fn read_inbox(&mut self, r: Review) {
        let kept: BTreeSet<&String> = r.lines.iter().filter_map(|l| l.hash.as_ref()).collect();
        self.approved.retain(|h| kept.contains(h));
        self.inbox = Some(r);
    }

    /// The marked link's index, when it was marked on this item.
    fn mark(&self, i: &Item) -> Option<usize> {
        self.link
            .as_ref()
            .filter(|(s, _)| *s == i.slug)
            .map(|(_, at)| *at)
    }

    /// A new read keeps the selection on the same slug when it is still shown, and otherwise
    /// in range of the rows and shown candidates.
    pub fn reselect(&mut self, was: Option<String>, q: &Queue, c: &[Candidate], now: i64) {
        let rows = self.shown(q, now);
        let n = rows.len() + self.shown_cands(c).len() + self.shown_inbox().len();
        let at = was.and_then(|s| rows.iter().position(|r| r.item.slug == s));
        self.table.keep(at, n);
    }

    /// `page` is the body's height in rows: PgUp/PgDn and space move the selection a page,
    /// Ctrl-d/Ctrl-u half of one, g/G to the first and last row. The app keeps the selected row
    /// in view, so every move scrolls the page with it.
    pub fn key(
        &mut self,
        k: KeyEvent,
        q: Option<&Queue>,
        c: &[Candidate],
        page: usize,
        now: i64,
    ) -> Ask {
        let busy = || Some(Err(BUSY.to_string()));
        if let Some(ask) = self.menu_key(k) {
            return ask;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        // `/ f s S x`, and every key while a query is being typed, are the shared table's.
        if !ctrl && (self.table.typing.is_some() || DataTable::owns(k.code)) {
            if self.table.key::<QueueRow>(k.code) == Took::View {
                (self.detail, self.link) = (false, None);
            }
            return Ask::Done;
        }
        let Some(q) = q else { return Ask::Pass };
        let rows = self.shown(q, now);
        let below = self.shown_cands(c).len() + self.shown_inbox().len();
        if self.table.moves(k, rows.len() + below, page) {
            self.link = None;
            return Ask::Done;
        }
        if ctrl {
            return Ask::Pass;
        }
        let item = rows.get(self.table.sel).map(|r| r.item);
        let links = item.filter(|_| self.detail).map_or(vec![], Item::links);
        let mark = item.and_then(|i| self.mark(i));
        match k.code {
            KeyCode::Char('l') if !links.is_empty() => {
                let at = mark.map_or(0, |at| (at + 1) % links.len());
                self.link = item.map(|i| (i.slug.clone(), at));
            }
            KeyCode::Enter if mark.is_some_and(|at| at < links.len()) => {
                self.link = None;
                return Ask::Follow(links[mark.unwrap_or_default()].link.clone());
            }
            KeyCode::Enter if item.is_some() => {
                (self.detail, self.link) = (!self.detail, None);
            }
            KeyCode::Esc if self.detail => (self.detail, self.link) = (false, None),
            KeyCode::Esc if !self.table.is_default() => self.table.clear(),
            KeyCode::Char('?') => self.legend = !self.legend,
            KeyCode::Char('C') => {
                self.cands_open = !self.cands_open;
                self.reselect(None, q, c, now);
            }
            KeyCode::Char('p') => match self.selected_cand(q, c, now) {
                _ if self.running.is_some() => self.said = busy(),
                Some(cand) => {
                    self.said = None;
                    return Ask::Promote(
                        format!("promote {} {}", cand.project, cand.key),
                        cand.start(),
                    );
                }
                None if !self.cands_open => {
                    self.said = Some(Err("C opens the candidates, then j/k onto one".into()))
                }
                None => self.said = Some(Err("j/k onto a candidate to promote it".into())),
            },
            KeyCode::Char('I') => {
                self.inbox_open = !self.inbox_open;
                self.reselect(None, q, c, now);
            }
            KeyCode::Char('m') => self.approve(q, c, now),
            KeyCode::Char('a' | 'c' | 'H') if self.running.is_some() => self.said = busy(),
            KeyCode::Char('a') => return Ask::Menu(None),
            KeyCode::Char('c') => match item {
                Some(i) if i.state == State::Done => self.said = Some(done_row(i)),
                Some(_) => return Ask::Menu(Some("item-cancel")),
                None => self.said = Some(Err("nothing active to cancel".into())),
            },
            KeyCode::Char('H') => return Ask::Switch,
            KeyCode::Char(c @ ('+' | '=' | '-')) => {
                let Some(i) = item else {
                    return Ask::Done;
                };
                if self.running.is_some() {
                    self.said = busy();
                    return Ask::Done;
                }
                if i.state == State::Done {
                    self.said = Some(done_row(i));
                    return Ask::Done;
                }
                match i.bumped(c != '-') {
                    Some(p) => return Ask::Bump(i.slug.clone(), p),
                    None => self.said = Some(Err(format!("{} is already {}", i.slug, i.priority))),
                }
            }
            _ => return Ask::Pass,
        }
        Ask::Done
    }
}

/// What a write asked while another runs is told.
const BUSY: &str = "an action is still running";

impl QueueView {
    /// A key while the menu is open: every key is its, and a Ctrl chord is never text for a field.
    /// None when no menu is open.
    fn menu_key(&mut self, k: KeyEvent) -> Option<Ask> {
        let m = self.menu.as_mut()?;
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(Ask::Done);
        }
        Some(match m.key(k.code) {
            actmenu::Took::Done => Ask::Done,
            actmenu::Took::Close => {
                self.menu = None;
                Ask::Done
            }
            actmenu::Took::Run(_, _) if self.running.is_some() => {
                self.menu = None;
                self.said = Some(Err(BUSY.into()));
                Ask::Done
            }
            actmenu::Took::Run(label, run) => {
                (self.menu, self.said) = (None, None);
                Ask::Run(label, run)
            }
        })
    }

    /// `m`: tick the selected inbox line for Apply, or untick it; a line with no kept answer, or
    /// one no sweep reads, says why it cannot be.
    fn approve(&mut self, q: &Queue, c: &[Candidate], now: i64) {
        match self.selected_line(q, c, now) {
            Some(l) if l.off || l.hash.is_none() => {
                self.said = Some(Err(acts::unkept(l).unwrap_or_default()))
            }
            Some(l) => {
                let h = l.hash.clone().unwrap_or_default();
                if !self.approved.remove(&h) {
                    self.approved.insert(h);
                }
            }
            None => self.said = Some(Err("j/k onto an inbox line to approve it".into())),
        }
    }
}

/// Why cancel and priority leave a finished item alone.
fn done_row(i: &Item) -> Result<String, String> {
    Err(format!("{} is done", i.slug))
}

/// One `label  value` line of the detail.
fn kv(k: &str, v: String, p: Palette, w: usize) -> Line<'static> {
    clip_line(
        Line::from(vec![Span::styled(format!("{k:<9}"), p.dim()), Span::raw(v)]),
        w,
    )
}

/// The detail's history: a heading with the attempts, then one line a step, or why there is none.
fn history(
    h: Option<&Result<History, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let head = |rest: String| clip_line(heading("HISTORY", rest, p), w);
    let h = match h {
        None => return vec![head("  reading...".into())],
        Some(Err(e)) => {
            return vec![
                head(String::new()),
                kv("", format!("no history: {e}"), p, w),
            ]
        }
        Some(Ok(h)) => h,
    };
    let cut = if h.steps > h.lines.len() {
        format!(", last {}", h.lines.len())
    } else {
        String::new()
    };
    let mut out = vec![head(format!(
        "  {}, {}{cut}",
        counted(h.attempts, "attempt"),
        counted(h.steps, "step")
    ))];
    if h.lines.is_empty() {
        out.push(Line::styled(
            format!("No steps in the last {} days.", h.days),
            p.dim(),
        ));
    }
    out.extend(h.lines.iter().map(|l| {
        let when =
            DateTime::parse_from_rfc3339(&l.at).map_or(l.at.clone(), |d| clock(d.timestamp(), now));
        clip_line(
            Line::from(vec![
                Span::styled(format!("{when:<12}"), p.dim()),
                Span::raw(l.text.clone()),
            ]),
            w,
        )
    }));
    out
}

/// A header's text, or None when it is blank.
fn some(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// The selected row in full: every header, then the timeline queued -> ready -> started ->
/// waiting -> finished -> merged with the minutes from the step before, then its history once
/// read (`hist`: None not asked, Some(None) reading).
fn detail(
    r: &QueueRow,
    mark: Option<usize>,
    hist: Option<Option<&Result<History, String>>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let (i, t) = (r.item, r.timing);
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(i.slug.clone(), p.head()),
            Span::raw(format!("  {}", i.title())),
        ]),
        w,
    )];
    let mut state_words = format!("{:?}", i.state).to_lowercase();
    if let Some(s) = some(&i.status) {
        state_words += &format!(" ({s})");
    }
    let mode = match some(&i.weight) {
        Some(wt) => format!("{} {wt}", i.mode),
        None => i.mode.clone(),
    };
    let mut fields = vec![
        ("state", state_words),
        ("priority", i.priority.clone()),
        ("project", i.project.clone()),
        ("mode", mode),
        ("kind", some(&i.kind).unwrap_or("").to_string()),
        ("size", some(&i.size).unwrap_or("").to_string()),
        ("points", i.points.map_or(String::new(), |n| n.to_string())),
        ("acct", some(&i.account).unwrap_or("").to_string()),
        ("harness", i.harness_label()),
        ("session", some(&i.session).unwrap_or("").to_string()),
        ("health", r.state_why().unwrap_or_default()),
        ("tags", i.tags.clone()),
        ("area", some(&i.area).unwrap_or("").to_string()),
        ("from", some(&i.from).unwrap_or("").to_string()),
        ("row", some(&i.row).unwrap_or("").to_string()),
        ("after", some(&i.after).unwrap_or("").to_string()),
        ("pr", i.pr_words().unwrap_or_default()),
        ("cost", i.cost().map(usd).unwrap_or_default()),
        (
            "timing",
            format!(
                "in {}  wait {}  run {}  lead {}",
                dur_min(t.in_state),
                dur_min(t.wait),
                dur_min(t.run),
                dur_min(t.lead)
            ),
        ),
    ];
    if i.unproven() {
        fields.push(("proof", "! no PR, no proof".into()));
    }
    out.extend(
        fields
            .into_iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(k, v)| kv(k, v, p, w)),
    );
    let links = i.links();
    if !links.is_empty() {
        out.push(Line::raw(""));
        out.push(Line::styled("opens (l marks, Enter opens)", p.head()));
        for (n, l) in links.iter().enumerate() {
            let on = mark == Some(n);
            let line = Line::from(vec![
                Span::styled(
                    format!("{} {:<9}", if on { ">" } else { " " }, l.what),
                    p.dim(),
                ),
                Span::styled(l.text.clone(), if on { p.head() } else { p.dim() }),
            ]);
            out.push(clip_line(line, w));
        }
    }
    out.push(Line::raw(""));
    out.push(Line::styled("timeline", p.head()));
    for st in i.timeline() {
        let value = match (&st.at, &st.sha) {
            (_, Some(sha)) => sha.chars().take(10).collect(),
            (Some(at), None) => {
                let when = chrono::DateTime::parse_from_rfc3339(at.trim())
                    .map_or(at.clone(), |d| clock(d.timestamp(), now));
                match st.gap_min {
                    Some(g) => format!("{when}  +{}", dur_min(Some(g))),
                    None => when,
                }
            }
            _ => continue,
        };
        out.push(kv(st.step, value, p, w));
    }
    if let Some(h) = hist {
        out.push(Line::raw(""));
        out.extend(history(h, p, now, w));
    }
    let task: Vec<&str> = i.task.lines().take(8).collect();
    if !task.is_empty() {
        out.push(Line::raw(""));
        out.extend(
            task.into_iter()
                .map(|l| clip_line(Line::raw(l.to_string()), w)),
        );
    }
    out
}

/// The table's lines (header first), one per drawn row, columns dropped by priority to fit `w`:
/// PLAN, MODE, ACCT, PTS, SIZE, KIND go first, then WAIT, ROW, FROM, RUN, SESSION, CI, PR, IN; STATE, TITLE,
/// `#`, PROJECT, PRIORITY and HOLD stay longest.
fn table(rows: &[QueueRow], v: &QueueView, p: Palette, w: usize) -> Vec<Line<'static>> {
    Table {
        header: HEADER.to_vec(),
        rows: rows.iter().map(|r| row(r, p)).collect(),
        keep: vec![
            4, 0, 2, 3, 5, 7, 10, 19, 18, 9, 6, 11, 8, 12, 13, 14, 15, 16, 17,
        ],
        flex: Some(1),
        flexmin: 20,
        flexkeep: true,
        right: vec![0, 7, 8, 9, 14],
        cap: vec![
            (2, 18),
            (5, 18),
            (6, 8),
            // PR: room for `home-config#875 +2`, an item landed in several repos.
            (10, 20),
            (11, 10),
            (12, 8),
            (15, 10),
            (17, 20),
        ],
        mark: v.table.mark::<QueueRow>(),
    }
    .fit(w, p.head())
}

/// What the rail draws from: the rail, whether Grafana is there for its graph link, and today's
/// merges by hour for done's detail (None when the kept day record is not today's).
pub type Flow<'a> = (&'a Rail, bool, Option<&'a hub_core::boards::HourGrid>);

/// The rail, and under it the picked link's panel (intake or dispatch).
fn rail(flow: Flow, v: &QueueView, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = flowline::lines(flow.0, &v.line, flow.1, flow.2, p, w);
    if let Some(link) = v.gates_open {
        out.push(Line::raw(""));
        out.extend(crate::flowgates::lines(link, v.gates.as_ref(), p, w));
    }
    out
}

/// The page, one line per table row. `win` is the app's scroll and the body's height: a row line
/// outside both that window and a body's height around the selection (where the app scrolls to
/// keep it in view) is left blank, so a frame formats a screen of rows, not thousands; the line
/// count stays, so the scroll and every row's place are the same. None formats every row
/// (`hub --once`).
#[allow(clippy::too_many_arguments)]
pub fn page(
    q: &Queue,
    v: &QueueView,
    cands: Option<&Result<Candidates, String>>,
    flow: Flow,
    p: Palette,
    now: i64,
    w: usize,
    win: Option<(usize, usize)>,
) -> (Vec<Line<'static>>, Option<usize>) {
    let mut out = rail(flow, v, p, w);
    for e in &q.errors {
        out.push(clip_line(Line::styled(e.text().to_string(), p.warn()), w));
    }
    // The window's medians are each on the rail state it measures (flow.rs `state_facts`).
    out.push(clip_line(heading("AGENT QUEUE", String::new(), p), w));
    let menu_at = menu_or_status(&mut out, v, p, w);
    let all = q.rows(at(now));
    let rows = v.drawn(&all);
    let mut chips = v.table.status(&all, p);
    chips.push(Span::styled(
        format!("    {} of {}", rows.len(), all.len()),
        p.dim(),
    ));
    out.push(clip_line(Line::from(chips), w));
    if v.legend {
        out.extend(DataTable::legend::<QueueRow>(p, w));
    }
    let (more, cand_at) = candidates(rows.len(), v, cands, p, w);
    let mut at_line = None;
    if let (true, Some(r)) = (v.detail, rows.get(v.table.sel)) {
        out.push(Line::raw(""));
        at_line = Some(out.len());
        let hist = v
            .history
            .as_ref()
            .filter(|(s, _)| *s == r.item.slug)
            .map(|(_, h)| h.as_ref());
        out.extend(detail(r, v.mark(r.item), hist, p, now, w));
    } else if rows.is_empty() {
        out.push(Line::styled(
            if all.is_empty() {
                "Nothing in the queue."
            } else {
                "No item matches (/ query, f state, x clears)."
            },
            p.dim(),
        ));
    } else {
        // The header is at `out.len()`, row i one line under it, the fold two under the last.
        let head = out.len();
        let total = head + 1 + rows.len() + 1 + more.len();
        let on_screen = |i: usize| match win {
            None => true,
            Some((scroll, h)) => {
                let top = scroll.min(total.saturating_sub(h));
                let line = head + 1 + i;
                (top..top + h).contains(&line) || i.abs_diff(v.table.sel) <= h + 2
            }
        };
        let kept: Vec<QueueRow> = rows
            .iter()
            .enumerate()
            .filter(|(i, _)| on_screen(*i))
            .map(|(_, r)| *r)
            .collect();
        let mut fitted = table(&kept, v, p, w).into_iter();
        let mut t: Vec<Line<'static>> = fitted.next().into_iter().collect();
        t.extend((0..rows.len()).map(|i| {
            if on_screen(i) {
                fitted.next().unwrap_or_default()
            } else {
                Line::default()
            }
        }));
        at_line = v.table.style(&mut t, p).map(|i| out.len() + i);
        out.append(&mut t);
    }
    let sel_at = at_line.or(folds(&mut out, rows.len(), (more, cand_at), v, cands, p, w));
    (out, menu_at.or(sel_at))
}

/// An open menu stands where the status line does; its first line's index, which the page keeps
/// in view.
fn menu_or_status(
    out: &mut Vec<Line<'static>>,
    v: &QueueView,
    p: Palette,
    w: usize,
) -> Option<usize> {
    let Some(m) = &v.menu else {
        out.push(status_line(v, p, w));
        return None;
    };
    let at = out.len();
    out.extend(m.lines(p, w));
    Some(at)
}

/// The folds under the table, CANDIDATES (drawn already, with its selected line) then INBOX; the
/// selected line's index in `out` when it is in one of them.
fn folds(
    out: &mut Vec<Line<'static>>,
    rows: usize,
    (more, cand_at): (Vec<Line<'static>>, Option<usize>),
    v: &QueueView,
    cands: Option<&Result<Candidates, String>>,
    p: Palette,
    w: usize,
) -> Option<usize> {
    out.push(Line::raw(""));
    let cand_at = cand_at.map(|a| a + out.len());
    out.extend(more);
    let above = rows
        + cands
            .and_then(|c| c.as_ref().ok())
            .map_or(0, |c| v.shown_cands(c.shown()).len());
    out.push(Line::raw(""));
    let top = out.len();
    let (lines, inbox_at) = inbox::fold(above, v, p, w);
    out.extend(lines);
    cand_at.or(inbox_at.map(|a| a + top))
}

/// The Candidates fold: its heading counts the agent backlog (`Candidates::backlog`, the Flow
/// rail's count too) and how many a worker takes; open,
/// it lists the first `CANDIDATES_SHOWN` in rank order and says how many more there are.
fn candidates(
    above: usize,
    v: &QueueView,
    cands: Option<&Result<Candidates, String>>,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let mark = if v.cands_open { "-" } else { "+" };
    let hint = if v.cands_open {
        "C folds, p promotes"
    } else {
        "C opens"
    };
    let (count, hint) = match cands {
        None => (String::new(), "reading".to_string()),
        Some(Err(_)) => (String::new(), String::new()),
        Some(Ok(c)) => (
            format!(" ({}, {} auto)", c.backlog(), c.auto),
            match c.as_of(chrono::Local::now()).as_str() {
                "" => hint.into(),
                t => format!("as of {t}  {hint}"),
            },
        ),
    };
    let mut out = vec![clip_line(
        heading(
            &format!("{mark} CANDIDATES{count}"),
            format!("  {hint}").trim_end(),
            p,
        ),
        w,
    )];
    let c = match cands {
        Some(Err(e)) => {
            out.push(clip_line(
                Line::styled(format!("No candidates: {e}"), p.warn()),
                w,
            ));
            return (out, None);
        }
        Some(Ok(c)) if v.cands_open => c,
        _ => return (out, None),
    };
    let shown = v.shown_cands(c.shown());
    if shown.is_empty() {
        out.push(Line::styled("No open board row to start.", p.dim()));
        return (out, None);
    }
    let rows = shown
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let style = if c.held {
                p.warn()
            } else if c.auto {
                p.good()
            } else {
                Default::default()
            };
            vec![
                cell(format!("{}", i + 1), Default::default()),
                c.project.clone().into(),
                c.key.clone().into(),
                c.title().into(),
                cell(c.start_label(), style),
                c.why_line().into(),
            ]
        })
        .collect();
    let mut t = Table {
        mark: None,
        header: vec!["#", "PROJECT", "KEY", "TASK", "START", "WHY"],
        rows,
        // The why never hides: project, then key, give way first.
        keep: vec![0, 4, 3, 2, 1],
        flex: Some(5),
        flexmin: 24,
        flexkeep: true,
        right: vec![0],
        cap: vec![(1, 22), (2, 16), (3, 40)],
    }
    .fit(w, p.head());
    let mut sel_at = None;
    if let Some(at) = v.table.sel.checked_sub(above).filter(|i| *i < shown.len()) {
        t[at + 1].style = p.sel();
        sel_at = Some(out.len() + at + 1);
    }
    out.append(&mut t);
    if c.more() > 0 {
        out.push(Line::styled(format!("+{} more", c.more()), p.dim()));
    }
    let reasons = c.reasons();
    if !reasons.is_empty() {
        let by: Vec<String> = reasons.iter().map(|(r, n)| format!("{r} {n}")).collect();
        out.push(clip_line(
            Line::styled(format!("blocked: {}", by.join(", ")), p.dim()),
            w,
        ));
    }
    if !c.uncovered.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!("worked on today, no worker: {}", c.uncovered.join(", ")),
                p.warn(),
            ),
            w,
        ));
    }
    (out, sel_at)
}

fn status_line(v: &QueueView, p: Palette, w: usize) -> Line<'static> {
    let l = if let Some(r) = &v.running {
        Line::styled(format!("Running {r}..."), p.dim())
    } else {
        match &v.said {
            Some(Ok(s)) => Line::styled(s.clone(), p.good()),
            Some(Err(e)) => Line::styled(e.clone(), p.bad()),
            None => Line::raw(""),
        }
    };
    clip_line(l, w)
}

#[cfg(test)]
pub(crate) mod tests;
