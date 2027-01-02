//! The Sessions tab's header and table. The rows are `hub_core::session_table`'s, the ones
//! agent-web draws: every live and parked session (`hub_core::session_actions`, the same reader
//! and the same actions as agent-web's session buttons), then what ended this week. The header is
//! `hub_core::capacity`'s, and each row's ETA is fleet-sessions' own. One
//! row is selected, a key per action opens the session's action menu (`actmenu`) at that row's
//! confirm, which asks as the action table says (Stop and Cancel twice) before anything runs, and
//! Enter opens the selected session's detail under the table.

use std::cell::Cell as Remembered;

use hub_core::action_table::{self, Args};
use hub_core::capacity::{Capacity, Part};
use hub_core::links::Link;
use hub_core::session_actions::{available, Action, Session, Snapshot};
use hub_core::session_page::{Part as PagePart, SessionPage};
use hub_core::session_table::{self, Feed, SessionRow, Source};
use hub_core::vocab::Vocab;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::actmenu::{Entry, Menu, Run, Took};
use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fleet;
use crate::fmt::{dash, Palette};

/// The fleet cells the detail leaves to the page's Worktree, PR and Plan parts.
const ON_PAGE: [&str; 7] = ["SYNC", "CONFLICTS", "TREE", "PR", "PRS", "CI", "PLAN"];

/// The key that asks for each action.
pub const KEYS: [(char, Action); 7] = [
    ('i', Action::Interrupt),
    ('p', Action::Park),
    ('u', Action::Unpark),
    ('m', Action::Move),
    ('x', Action::Stop),
    ('c', Action::Cancel),
    ('a', Action::ApprovePlan),
];

/// What the open detail's heading starts with, which the page finds it by.
pub const DETAIL_HEAD: &str = "DETAIL  ";

/// What a session key on the Sessions tab asks the app to do.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Nothing: the key was not one of the controls' own.
    Pass,
    /// The key was handled here (a move, a menu key).
    Done,
    /// Run this action-table row now, confirmed: (the status line's words, the row, its params).
    Run(String, &'static str, Args),
}

#[derive(Default)]
pub struct Controls {
    pub snap: Option<Snapshot>,
    /// The open action menu: a session's actions, or a stopped timer's Reload; while it is open
    /// every key is its.
    pub menu: Option<Menu>,
    /// The action now running, as "park session lab/x:1".
    pub running: Option<String>,
    /// The last action's answer: its output, or why it failed or was refused.
    pub said: Option<Result<String, String>>,
    /// fleet-sessions' session objects (state.json `sessions`), joined to the snapshot by target.
    pub state: Vec<Value>,
    /// The state document's bucket vocabulary, which orders the rows.
    vocab: Vocab,
    /// One line per fleet worker the state says did not answer (`session_table::silent`).
    pub silent: Vec<String>,
    /// The selected session's detail is shown under the table (Enter).
    pub open: bool,
    /// The row whose page was last asked for, and its answer once read: None when nothing names it.
    asked: Option<String>,
    page: Option<(String, Option<SessionPage>)>,
    pub table: DataTable,
    /// What the table reads beyond the state document, and the header.
    pub feed: Feed,
    pub capacity: Option<Capacity>,
    /// `session_table::rows` over the sources above, rebuilt when one moves.
    all: Vec<SessionRow>,
    /// Lines above the first row as last drawn, which the scroll follows the selection by.
    above: Remembered<usize>,
}

/// One table row, with the state-document object and live session it has, if any.
pub struct Row<'a> {
    /// The row's key: the target of a live row, else the item or session id.
    pub target: &'a str,
    pub row: &'a SessionRow,
    pub state: Option<&'a Value>,
    pub live: Option<&'a (hub_core::session_actions::Agent, Session)>,
}

impl Controls {
    fn agents(&self) -> &[(hub_core::session_actions::Agent, Session)] {
        self.snap.as_ref().map_or(&[], |s| s.agents.as_slice())
    }

    /// Every row the view keeps, in the table's own order or the view's sort. agent-web draws its
    /// first `open_rows`; here the page scrolls one-line rows and the frame paints the window
    /// that follows the selection.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let agents = self.agents();
        self.table
            .view
            .apply(&self.all)
            .into_iter()
            .map(|r| {
                let on = r.source == Source::Live;
                Row {
                    target: &r.key,
                    row: r,
                    state: self
                        .state
                        .iter()
                        .find(|x| on && x["target"] == r.target.as_str()),
                    live: agents.iter().find(|(_, s)| {
                        (on && s.target == r.target)
                            || (!r.session_id.is_empty() && s.session_id == r.session_id)
                    }),
                }
            })
            .collect()
    }

    /// Every row before the view, as the Overview's Sessions card counts them; None until the first
    /// snapshot, so the card reads as reading and never as no sessions.
    pub fn all(&self) -> Option<&[SessionRow]> {
        self.snap.as_ref().map(|_| self.all.as_slice())
    }

    /// The shown row a session page id names (`hub_core::session_page::find`): a session id, a
    /// live row's target or an ended row's item, as `#sessions/sessions/<id>` resolves on the web.
    pub fn position(&self, id: &str) -> Option<usize> {
        let key = &hub_core::session_page::find(&self.all, id)?.key;
        self.rows().iter().position(|r| r.target == key)
    }

    fn len(&self) -> usize {
        self.table.view.apply(&self.all).len()
    }

    /// Rebuild the rows after `change`, keeping the selection on the same row when it is still
    /// there.
    fn moved(&mut self, change: impl FnOnce(&mut Self)) {
        let was = self.selected_key();
        change(self);
        self.all = session_table::rows(&self.state, &self.vocab, &self.feed, self.agents());
        let rows = self.rows();
        let at = was.and_then(|t| rows.iter().position(|r| r.target == t));
        self.table.keep(at, rows.len());
    }

    /// A new snapshot.
    pub fn set(&mut self, snap: Snapshot) {
        self.moved(|c| c.snap = Some(snap));
    }

    /// A new state document.
    pub fn read(&mut self, doc: &Value) {
        let sessions = doc["sessions"].as_array().cloned().unwrap_or_default();
        let vocab = Vocab::from_state(doc);
        let silent = session_table::silent(doc);
        self.moved(|c| {
            c.state = sessions;
            c.vocab = vocab;
            c.silent = silent;
        });
    }

    /// New ended rows. The open page is read again with them.
    pub fn read_feed(&mut self, feed: Feed) {
        self.moved(|c| c.feed = feed);
        self.asked = None;
    }

    /// What to read the open detail's page from, when it shows no read of the selected row yet.
    pub fn wants_page(&mut self) -> Option<(String, Vec<SessionRow>, Vec<Value>)> {
        if !self.open {
            self.asked = None;
            return None;
        }
        let id = self.selected_key()?;
        if self.asked.as_ref() == Some(&id) {
            return None;
        }
        self.asked = Some(id.clone());
        Some((id, self.all.clone(), self.state.clone()))
    }

    /// A page read; one for a row left since is dropped.
    pub fn read_page(&mut self, id: String, page: Option<SessionPage>) {
        if self.asked.as_ref() == Some(&id) {
            self.page = Some((id, page));
        }
    }

    fn selected_key(&self) -> Option<String> {
        self.rows()
            .get(self.table.sel)
            .map(|r| r.target.to_string())
    }

    /// The controls' own keys; with the menu open every key is the menu's.
    pub fn key(&mut self, k: KeyEvent) -> Ask {
        if let Some(m) = &mut self.menu {
            match m.key(k.code) {
                Took::Done => {}
                Took::Close => self.menu = None,
                Took::Run(label, Run::Table { name, args }) => {
                    self.menu = None;
                    return Ask::Run(label, name, args);
                }
                Took::Run(label, Run::Board(_)) => {
                    self.menu = None;
                    self.said = Some(Err(format!("{label}: not a session action")));
                }
            }
            return Ask::Done;
        }
        // The shared table keys, but for `x`, which stays Stop here: Esc clears the view instead.
        if self.table.typing.is_some() || matches!(k.code, KeyCode::Char('/' | 'f' | 's' | 'S')) {
            self.table.key::<SessionRow>(k.code);
            return Ask::Done;
        }
        match k.code {
            // PgUp/PgDn, space and g/G scroll the page, the detail under the table with it.
            KeyCode::Char('j' | 'k') | KeyCode::Down | KeyCode::Up
                if self.table.moves(k, self.len(), 1) =>
            {
                Ask::Done
            }
            KeyCode::Enter => {
                self.open = !self.open;
                Ask::Done
            }
            KeyCode::Esc if self.open => {
                self.open = false;
                Ask::Done
            }
            KeyCode::Esc if !self.table.is_default() => {
                self.table.clear();
                Ask::Done
            }
            KeyCode::Char('T') => {
                self.arm_start();
                Ask::Done
            }
            KeyCode::Char(ch) => match KEYS.iter().find(|(c, _)| *c == ch) {
                Some((_, a)) => {
                    self.arm(*a);
                    Ask::Done
                }
                None => Ask::Pass,
            },
            _ => Ask::Pass,
        }
    }

    /// Open the first stopped timer's Reload at its confirm, asked in the part's own words (as
    /// agent-web's capacity bar asks it), or say there is none.
    fn arm_start(&mut self) {
        let mut parts = self.capacity.iter().flat_map(|c| &c.parts);
        let menu = match parts.find_map(|p| Some((p.action?, p.confirm.full().to_string()))) {
            Some((name, ask)) => action_table::find(name)
                .map(|def| Menu::new("runners", vec![Entry::row(&def, Args::new()).asking(ask)]))
                .and_then(|m| m.armed(name))
                .ok_or_else(|| format!("no {name} row in the action table")),
            None => Err("no timer is stopped".into()),
        };
        self.open_menu(Some(menu));
    }

    /// Open the selected session's menu at an action's confirm, or say why it is not offered.
    fn arm(&mut self, a: Action) {
        let menu = self.offer(a);
        self.open_menu(menu);
    }

    fn open_menu(&mut self, menu: Option<Result<Menu, String>>) {
        if self.running.is_some() {
            self.said = Some(Err("an action is still running".into()));
            return;
        }
        match menu {
            Some(Ok(m)) => {
                self.said = None;
                self.menu = Some(m);
            }
            Some(Err(e)) => self.said = Some(Err(e)),
            None => {}
        }
    }

    /// The selected session's action menu, each action it offers an action-table row on its
    /// target, opened at `a`'s confirm; or why `a` is not offered.
    fn offer(&self, a: Action) -> Option<Result<Menu, String>> {
        let snap = self.snap.as_ref()?;
        let rows = self.rows();
        let row = rows.get(self.table.sel)?;
        let Some((_, s)) = row.live else {
            return Some(Err(format!(
                "{} is not a live or parked session on this machine: nothing to act on",
                row.target
            )));
        };
        let offered = available(s);
        if !offered.contains(&a) {
            let names: Vec<&str> = offered.iter().map(|a| a.name()).collect();
            return Some(Err(format!(
                "{} is not offered for {}; it offers {}",
                a.name(),
                s.target,
                names.join(", ")
            )));
        }
        // The accounts a move can go to: all but the session's own.
        let to: Vec<String> = (snap.accounts.iter())
            .filter(|x| **x != s.account)
            .cloned()
            .collect();
        const NO_ACCOUNT: &str = "no other account in the claude-acct accounts file";
        if a == Action::Move && to.is_empty() {
            return Some(Err(NO_ACCOUNT.into()));
        }
        let entries = offered.iter().filter_map(|x| {
            let def = action_table::find(x.name())?;
            let e = Entry::row(&def, Args::from([("target".into(), s.target.clone())]));
            Some(match x {
                Action::Move if to.is_empty() => e.off(NO_ACCOUNT),
                Action::Move => e.pick("account", to.clone()),
                _ => e,
            })
        });
        let menu = Menu::new(format!("session {}", s.target), entries.collect());
        Some(
            menu.armed(a.name())
                .ok_or_else(|| format!("no {} row in the action table", a.name())),
        )
    }

    /// The capacity line (one part a line when it does not fit), what could not be read, the
    /// sessions with no queue item, and the chips.
    fn head(&self, p: Palette, w: usize) -> Vec<Line<'static>> {
        let mut out = vec![];
        let warn = |e: &str| clip_line(Line::styled(e.to_string(), p.warn()), w);
        if let Some(c) = &self.capacity {
            let span = |x: &Part| {
                let hint = if x.action.is_some() {
                    " (T reloads the runners)"
                } else {
                    ""
                };
                let style = if x.warn { p.warn() } else { Style::new() };
                Span::styled(format!("{}{hint}", x.text), style)
            };
            let spans: Vec<Span> = c.parts.iter().map(span).collect();
            let long: usize = spans.iter().map(|s| s.content.len() + 3).sum();
            if long <= w + 3 {
                let mut line = vec![];
                for (i, s) in spans.into_iter().enumerate() {
                    if i > 0 {
                        line.push(Span::raw(" | "));
                    }
                    line.push(s);
                }
                out.push(Line::from(line));
            } else {
                out.extend(spans.into_iter().map(|s| clip_line(Line::from(s), w)));
            }
            out.extend(c.errors.iter().map(|e| warn(e.text())));
            if c.unlinked > 0 {
                let has = if c.unlinked == 1 {
                    "session has"
                } else {
                    "sessions have"
                };
                let t = format!("{} {has} no queue item (/item:none)", c.unlinked);
                out.push(clip_line(Line::styled(t, p.dim()), w));
            }
        }
        let feed = self.feed.errors.iter().map(|e| e.full());
        out.extend(feed.chain(self.silent.iter().map(String::as_str)).map(warn));
        let chips = self.table.status(&self.all, p);
        out.push(clip_line(Line::from(chips), w));
        out
    }

    /// The header, the session table (the selected row reversed), then the confirm, the running
    /// action or the last answer, then the selected session's detail when it is open.
    pub fn lines(&self, p: Palette, w: usize) -> Vec<Line<'static>> {
        let rows = self.rows();
        if self.snap.is_none() && rows.is_empty() {
            return vec![Line::styled("Reading sessions...", p.dim())];
        }
        let mut out = self.head(p, w);
        self.above.set(out.len() + 1);
        if rows.is_empty() {
            let none = if self.all.is_empty() {
                "No sessions, live or ended this week."
            } else {
                "No sessions match."
            };
            out.push(Line::styled(none, p.dim()));
        } else {
            let cells: Vec<Vec<Cell>> = rows.iter().map(|r| self.row(r, p)).collect();
            let mut t = Table {
                mark: self.table.mark::<SessionRow>(),
                // The first seventeen are `SessionRow::COLUMNS`, in its order, so the sort mark lands.
                header: vec![
                    "STAGE", "ACTIVITY", "PROJECT", "TASK", "BY", "PR", "PLAN", "IDLE", "CTX",
                    "ACCOUNT", "HARNESS", "MODEL", "CLOSE", "ITEM", "SOURCE", "SESSION", "MACHINE",
                    "ETA", "YOU", "ASK", "WHY",
                ],
                rows: cells,
                keep: vec![
                    0, 3, 5, 6, 7, 15, 2, 9, 19, 18, 8, 4, 1, 17, 16, 10, 11, 12, 13, 14,
                ],
                flex: Some(20),
                flexmin: if w >= 100 { 30 } else { 12 },
                flexkeep: w >= 100,
                right: vec![7, 8],
                cap: vec![
                    (1, 22),
                    (2, 16),
                    (3, 30),
                    (10, 16),
                    (11, 16),
                    (13, 22),
                    (15, fleet::NAME_MAX),
                    (16, 18),
                    (17, 22),
                ],
            }
            .fit(w, p.head());
            self.table.style(&mut t, p);
            out.append(&mut t);
        }
        match &self.menu {
            Some(m) => out.extend(m.lines(p, w)),
            None => out.push(self.status_line(p, w)),
        }
        if self.open {
            out.extend(self.detail(rows.get(self.table.sel), p, w));
        }
        out
    }

    /// Lines above the first row, as last drawn.
    pub fn above(&self) -> usize {
        self.above.get()
    }

    /// The ETA: fleet-sessions' own.
    fn eta(r: &Row) -> Cell {
        match r.state.and_then(|x| x["eta"].as_str()) {
            Some(e) if !e.is_empty() => e.into(),
            _ => "-".into(),
        }
    }

    fn row(&self, r: &Row, p: Palette) -> Vec<Cell> {
        let x = r.row;
        let f = r.state.map(|x| fleet::row(x, p));
        let at = |j: usize| f.as_ref().map_or_else(|| Cell::from("-"), |f| f[j].clone());
        let (stage, why) = match (&f, r.live) {
            (Some(_), _) => (at(2), at(16)),
            (None, Some((a, s))) if x.source == Source::Live => {
                let state = if s.parked {
                    cell("parked", p.warn())
                } else {
                    cell(a.status.clone(), status_style(&a.status, p))
                };
                (state, a.summary.clone().into())
            }
            (None, _) => (cell(x.bucket.clone(), p.good()), "-".into()),
        };
        let ask = match r.live {
            Some((a, s)) => match (&a.ask, s.approve_key) {
                (Some(q), _) => cell(q.clone(), p.warn()),
                (None, Some(_)) => cell("plan ready", p.warn()),
                _ => "".into(),
            },
            None => "".into(),
        };
        let task = match x.task.text() {
            "" => dash(r.live.map_or("", |(a, _)| a.plan_slug.as_str())).into(),
            t => t.into(),
        };
        let pr = match &x.pr {
            Some(n) => cell(
                format!("#{n} {} {}", x.pr_state, x.ci)
                    .trim_end()
                    .to_string(),
                fleet::ci_style(p, &x.ci),
            ),
            None => "-".into(),
        };
        let plan = match (x.phases_done, x.phases_total) {
            (Some(d), Some(t)) if t > 0 => format!("{d}/{t}").into(),
            _ => "-".into(),
        };
        let idle = if x.ended.is_empty() {
            at(13)
        } else {
            x.ended.as_str().into()
        };
        let session = match x.source {
            Source::Live => fleet::short(r.target),
            _ => x.session_id.chars().take(8).collect(),
        };
        let attached = r.live.is_some_and(|(_, s)| s.attached);
        let here = if attached { "here" } else { "" };
        vec![
            stage,
            dash(x.activity.text()).into(),
            dash(&x.project).into(),
            task,
            dash(&x.by).into(),
            pr,
            plan,
            idle,
            x.context_pct.map_or("-".into(), |c| format!("{c}%").into()),
            dash(&x.account).into(),
            dash(&x.harness).into(),
            dash(&x.model).into(),
            dash(&x.close).into(),
            dash(&x.slug).into(),
            x.source.name().into(),
            session.into(),
            cell(dash(&x.runs_on), p.dim()),
            Self::eta(r),
            cell(here, p.good()),
            ask,
            why,
        ]
    }

    /// Everything known about one session: each state-document cell, the live session's own
    /// fields (its open phases among them), what it last said and what blocks it.
    fn detail(&self, r: Option<&Row>, p: Palette, w: usize) -> Vec<Line<'static>> {
        let Some(r) = r else { return vec![] };
        let mut out = vec![
            Line::raw(""),
            clip_line(
                Line::styled(
                    format!("{DETAIL_HEAD}{}   Enter or Esc closes", r.target),
                    p.head(),
                ),
                w,
            ),
        ];
        let field = |k: &str, v: &str| {
            clip_line(
                Line::from(vec![
                    ratatui::text::Span::styled(format!("  {k:<10} "), p.dim()),
                    ratatui::text::Span::raw(v.to_string()),
                ]),
                w,
            )
        };
        let page = self.page.as_ref().filter(|(id, _)| id == r.target);
        match page.map(|(_, p)| p.as_ref()) {
            None => out.push(field("PAGE", "reading")),
            Some(None) => out.push(field("PAGE", "nothing names this session")),
            Some(Some(page)) => {
                for e in &page.errors {
                    out.push(field("ERROR", e.full()));
                }
                for part in &page.parts {
                    out.push(page_field(part, p, w));
                }
            }
        }
        if let Some(x) = r.state {
            for (k, c) in fleet::HEAD.iter().zip(fleet::row(x, p)).skip(1) {
                if !ON_PAGE.contains(k) && !matches!(c.text.as_str(), "-" | "") {
                    out.push(field(k, &c.text));
                }
            }
            if let Some(v) = x["said"].as_str().filter(|v| !v.is_empty() && *v != "-") {
                out.push(field("SAID", &v.replace('\n', " ")));
            }
            for b in x["blockers"].as_array().into_iter().flatten() {
                if let Some(b) = b.as_str() {
                    out.push(field("BLOCKER", b));
                }
            }
        }
        if let Some((_, s)) = r.live {
            out.push(field("ACCOUNT", &s.account));
            let offered: Vec<&str> = available(s).iter().map(|a| a.name()).collect();
            out.push(field("OFFERS", &offered.join(", ")));
        }
        if r.row.source != Source::Live {
            let card = page
                .and_then(|(_, p)| p.as_ref())
                .map(|p| p.card_md.as_str());
            out.push(field("OUTCOME", ""));
            for l in card.unwrap_or_default().lines() {
                out.push(clip_line(Line::raw(format!("  {l}")), w));
            }
            return out;
        }
        out
    }

    /// The running action or the last answer.
    fn status_line(&self, p: Palette, w: usize) -> Line<'static> {
        let l = if let Some(r) = &self.running {
            Line::styled(format!("Running {r}..."), p.dim())
        } else {
            match &self.said {
                Some(Ok(s)) => Line::styled(s.clone(), p.good()),
                Some(Err(e)) => Line::styled(e.clone(), p.bad()),
                None => Line::raw(""),
            }
        };
        clip_line(l, w)
    }
}

/// One part of the page. A URL is printed, since nothing here is clicked; a link to a record in
/// the hub is not, since its value already names that record.
pub(crate) fn page_field(part: &PagePart, p: Palette, w: usize) -> Line<'static> {
    let url = match &part.link {
        Some(Link::Url(u)) => Some(u),
        _ => None,
    };
    let text = match url {
        Some(u) => format!("{}  {u}", part.text.full()),
        None => part.text.full().to_string(),
    };
    let style = if part.warn {
        p.warn()
    } else {
        Default::default()
    };
    clip_line(
        Line::from(vec![
            Span::styled(format!("  {:<10} ", part.label.to_uppercase()), p.dim()),
            Span::styled(text, style),
        ]),
        w,
    )
}

fn status_style(s: &str, p: Palette) -> ratatui::style::Style {
    match s {
        "waiting" => p.warn(),
        "busy" => p.good(),
        _ => Default::default(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use hub_core::session_actions::{Agent, Session};

    /// Two sessions: one attached and live with a queue item, one parked.
    pub fn fixture() -> Snapshot {
        Snapshot {
            agents: vec![live(), parked()],
            accounts: vec!["main".into(), "alt".into(), "bnb".into()],
        }
    }

    fn live() -> (Agent, Session) {
        let a = Agent {
            target: "lab/dotfiles-agent-3:2".into(),
            status: "idle".into(),
            summary: "session controls".into(),
            plan_slug: "new-curious-garden".into(),
            ask: Some("a1".into()),
            server: "lab".into(),
            tmux_session: "dotfiles-agent-3".into(),
            pane: "lab/%7".into(),
            window_id: "@4".into(),
            pid: 4242,
            attached: true,
            account: "bnb".into(),
            ..Default::default()
        };
        let mut s = Session::from(&a);
        s.item_ids = vec!["fix-the-thing".into()];
        (a, s)
    }

    fn parked() -> (Agent, Session) {
        let a = Agent {
            target: "lab/dotfiles-agent-9:1".into(),
            status: "parked".into(),
            summary: "parked (park)".into(),
            server: "lab".into(),
            tmux_session: "dotfiles-agent-9".into(),
            account: "main".into(),
            parked: true,
            ..Default::default()
        };
        let s = Session::from(&a);
        (a, s)
    }

    fn press(c: &mut Controls, k: KeyCode) -> Ask {
        c.key(KeyEvent::from(k))
    }

    fn on(target: &str, extra: &[(&str, &str)]) -> Args {
        let mut args = Args::from([("target".to_string(), target.to_string())]);
        args.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        args
    }

    #[test]
    fn a_approves_only_a_session_whose_pane_shows_the_plan_dialog() {
        let mut c = Controls::default();
        c.set(fixture());
        press(&mut c, KeyCode::Char('a'));
        assert!(c.menu.is_none());
        assert!(matches!(&c.said, Some(Err(e)) if e.contains("approve-plan is not offered")));
        let mut snap = fixture();
        snap.agents[0].1.approve_key = Some('1');
        c.set(snap);
        press(&mut c, KeyCode::Char('a'));
        assert!(
            text(&c, 200).contains("Approve plan? This will"),
            "{}",
            text(&c, 200)
        );
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Run(
                "approve plan lab/dotfiles-agent-3:2".into(),
                "approve-plan",
                on("lab/dotfiles-agent-3:2", &[])
            )
        );
        assert!(c.menu.is_none());
    }

    // The action table says Stop asks twice (danger), as agent-web's button does: one y runs
    // nothing.
    #[test]
    fn x_then_one_y_runs_nothing_and_a_second_y_stops() {
        let mut c = Controls::default();
        c.set(fixture());
        press(&mut c, KeyCode::Char('x'));
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Done,
            "one y runs nothing"
        );
        assert!(text(&c, 200).contains("Sure? "), "{}", text(&c, 200));
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Run(
                "stop session lab/dotfiles-agent-3:2".into(),
                "stop",
                on("lab/dotfiles-agent-3:2", &[])
            )
        );
    }

    #[test]
    fn a_move_picks_another_account_then_asks() {
        let mut c = Controls::default();
        c.set(fixture());
        assert_eq!(press(&mut c, KeyCode::Char('m')), Ask::Done);
        assert!(text(&c, 200).contains("< main >"), "{}", text(&c, 200));
        let Some(Entry { fields, .. }) = c.menu.as_ref().and_then(|m| m.selected()) else {
            panic!("the menu opens at move");
        };
        assert_eq!(
            fields[0].choices,
            vec!["main", "alt"],
            "never the account it is on"
        );
        press(&mut c, KeyCode::Right);
        assert!(text(&c, 200).contains("< alt >"));
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Done,
            "y is no account"
        );
        assert_eq!(
            press(&mut c, KeyCode::Enter),
            Ask::Done,
            "Enter goes to the confirm"
        );
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Run(
                "move to account lab/dotfiles-agent-3:2".into(),
                "move",
                on("lab/dotfiles-agent-3:2", &[("account", "alt")])
            )
        );
        assert!(c.menu.is_none());
    }

    #[test]
    fn n_or_esc_leaves_the_confirm_and_runs_nothing() {
        let mut c = Controls::default();
        c.set(fixture());
        for k in [KeyCode::Char('n'), KeyCode::Esc] {
            press(&mut c, KeyCode::Char('x'));
            assert!(c.menu.is_some());
            assert_eq!(press(&mut c, k), Ask::Done);
            assert!(!text(&c, 200).contains("This will"), "the confirm is gone");
            assert_eq!(press(&mut c, KeyCode::Esc), Ask::Done);
            assert!(c.menu.is_none(), "Esc on the list closes it");
        }
    }

    #[test]
    fn a_parked_row_offers_only_unpark() {
        let mut c = Controls::default();
        c.set(fixture());
        press(&mut c, KeyCode::Char('j'));
        press(&mut c, KeyCode::Char('x'));
        assert!(c.menu.is_none());
        assert!(matches!(&c.said, Some(Err(e)) if e.contains("offers unpark")));
        press(&mut c, KeyCode::Char('u'));
        assert_eq!(
            press(&mut c, KeyCode::Enter),
            Ask::Run(
                "unpark session lab/dotfiles-agent-9:1".into(),
                "unpark",
                on("lab/dotfiles-agent-9:1", &[])
            )
        );
    }

    #[test]
    fn the_selection_follows_its_target_across_a_reread() {
        let mut c = Controls::default();
        c.set(fixture());
        press(&mut c, KeyCode::Char('j'));
        let mut f = fixture();
        f.agents.remove(0);
        c.set(f);
        assert_eq!(c.table.sel, 0);
        assert_eq!(c.rows()[0].target, "lab/dotfiles-agent-9:1");
        assert_eq!(press(&mut c, KeyCode::Char('q')), Ask::Pass);
    }

    fn capacity(stopped: bool) -> Capacity {
        Capacity {
            parts: vec![
                Part {
                    text: hub_core::display::Shown::note("2 live: 2 hand"),
                    ..Part::default()
                },
                Part {
                    text: hub_core::display::Shown::note(if stopped {
                        "shepherd timer stopped"
                    } else {
                        "shepherd on"
                    }),
                    warn: stopped,
                    action: stopped.then_some("runners-reload"),
                    confirm: hub_core::display::Shown::note(if stopped {
                        "Reload the runners?"
                    } else {
                        ""
                    }),
                    ..Part::default()
                },
            ],
            unlinked: 2,
            errors: vec![],
            ..Capacity::default()
        }
    }

    fn ended() -> Feed {
        let item = serde_json::json!({"slug": "ucp-394", "project": "apociseum", "state": "done",
            "task": "ucp-394 fix", "finished": fleet_base::clock::local_is(agent_core::now()),
            "sessions": "sid-ended", "pr": "Kblack0610/x#1915", "merged": "abc", "status": "ok"});
        Feed {
            items: hub_core::queue::parse(&item.to_string()),
            ..Feed::default()
        }
    }

    fn text(c: &Controls, w: usize) -> String {
        let p = Palette { no_color: true };
        let lines = c.lines(p, w);
        let plain = lines.iter().map(crate::fit::plain);
        plain.collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_stopped_timer_starts_only_after_its_confirm() {
        let mut c = Controls::default();
        c.set(fixture());
        c.capacity = Some(capacity(true));
        assert!(text(&c, 140).contains("shepherd timer stopped (T reloads the runners)"));
        assert!(text(&c, 140).contains("\n2 sessions have no queue item (/item:none)"));

        press(&mut c, KeyCode::Char('T'));
        assert!(
            text(&c, 140).contains("\nReload the runners?"),
            "{}",
            text(&c, 140)
        );
        assert_eq!(press(&mut c, KeyCode::Char('n')), Ask::Done);
        assert_eq!(press(&mut c, KeyCode::Esc), Ask::Done);
        assert!(c.menu.is_none());

        press(&mut c, KeyCode::Char('T'));
        assert_eq!(
            press(&mut c, KeyCode::Char('j')),
            Ask::Done,
            "only y or n answers"
        );
        assert_eq!(
            press(&mut c, KeyCode::Char('y')),
            Ask::Run("reload".into(), "runners-reload", Args::new())
        );
    }

    // The confirm is asked in its whole words: a sentence past the note's cap keeps its last clause.
    #[test]
    fn a_long_confirm_is_asked_whole() {
        let mut c = Controls::default();
        let mut cap = capacity(true);
        let long = format!(
            "{} and drop its queue?",
            "Reload every runner pool ".repeat(10)
        );
        cap.parts[1].confirm = hub_core::display::Shown::note(&long);
        assert_ne!(cap.parts[1].confirm.text(), long.trim(), "the note cuts it");
        c.capacity = Some(cap);
        press(&mut c, KeyCode::Char('T'));
        let asked = c.menu.as_ref().and_then(|m| m.selected()?.ask.clone());
        assert!(
            asked
                .as_deref()
                .is_some_and(|q| q.ends_with("drop its queue?")),
            "{asked:?}"
        );
    }

    #[test]
    fn t_says_so_when_no_timer_is_stopped() {
        let mut c = Controls::default();
        c.set(fixture());
        c.capacity = Some(capacity(false));
        press(&mut c, KeyCode::Char('T'));
        assert!(c.menu.is_none());
        assert!(matches!(&c.said, Some(Err(e)) if e.contains("no timer")));
    }

    #[test]
    fn every_ended_row_is_kept_past_the_webs_cap_and_j_reaches_the_last() {
        let mut c = Controls::default();
        c.set(fixture());
        let items: Vec<String> = (0..250)
            .map(|i| {
                serde_json::json!({"slug": format!("end-{i}"), "project": "p", "state": "done",
                    "task": format!("task {i}"), "finished": fleet_base::clock::local_is(agent_core::now()),
                    "sessions": format!("sid-{i}"), "status": "ok"})
                .to_string()
            })
            .collect();
        c.read_feed(Feed {
            items: hub_core::queue::parse(&items.join("\n")),
            ..Feed::default()
        });
        assert_eq!(c.rows().len(), 2, "the table opens on the two live rows");
        while c.table.view.state != "all" {
            press(&mut c, KeyCode::Char('f'));
        }
        assert_eq!(
            c.rows().len(),
            252,
            "all: two live rows and every ended one"
        );
        for _ in 0..300 {
            press(&mut c, KeyCode::Char('j'));
        }
        assert_eq!(c.table.sel, 251, "j walks to the last row");
        let out = text(&c, 200);
        assert!(out.contains("task 0") && out.contains("task 249"), "{out}");
        assert!(!out.contains("older"), "no row is left out");
    }

    #[test]
    fn the_done_today_chip_shows_what_ended_and_its_source() {
        let mut c = Controls::default();
        c.set(fixture());
        c.read_feed(ended());
        for _ in 0..4 {
            press(&mut c, KeyCode::Char('f'));
        }
        let rows = c.rows();
        assert_eq!(rows.len(), 1, "{}", text(&c, 200));
        assert_eq!(rows[0].row.source, Source::Queue);
        assert!(rows[0].live.is_none());
        drop(rows);
        let out = text(&c, 200);
        assert!(out.contains("#1915") && out.contains("queue"), "{out}");

        press(&mut c, KeyCode::Enter);
        assert!(text(&c, 200).contains("ucp-394"));

        // No action reaches an ended row, and Esc closes the detail before it clears the view.
        press(&mut c, KeyCode::Esc);
        assert_eq!(c.rows().len(), 1);
        press(&mut c, KeyCode::Esc);
        assert_eq!(
            c.rows().len(),
            2,
            "the live rows, the table's own opening view"
        );
    }

    #[test]
    fn the_query_keys_are_the_tables_until_it_is_applied() {
        let mut c = Controls::default();
        c.set(fixture());
        press(&mut c, KeyCode::Char('/'));
        for k in "agent-9".chars() {
            assert_eq!(press(&mut c, KeyCode::Char(k)), Ask::Done);
        }
        assert!(c.menu.is_none(), "a typed letter arms no action");
        press(&mut c, KeyCode::Enter);
        assert_eq!(c.rows().len(), 1);
        assert_eq!(c.rows()[0].target, "lab/dotfiles-agent-9:1");
    }

    #[test]
    fn the_header_breaks_a_line_a_part_at_80_columns() {
        let mut c = Controls::default();
        c.set(fixture());
        let mut cap = capacity(true);
        cap.parts[0].text = hub_core::display::Shown::note(
            "14 hand, 18 dispatched (0/40 run units, 3 per pass), 6 other",
        );
        c.capacity = Some(cap);
        let p = Palette { no_color: true };
        let lines: Vec<String> = c.lines(p, 80).iter().map(crate::fit::plain).collect();
        assert!(
            lines[0].starts_with("14 hand") && !lines[0].contains('|'),
            "{lines:?}"
        );
        assert!(lines[1].starts_with("shepherd timer stopped"), "{lines:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= 80), "{lines:?}");
        assert_eq!(
            c.above(),
            lines.iter().position(|l| l.starts_with("STAGE")).unwrap() + 1
        );
    }
}
