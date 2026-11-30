//! The Costs tab: `hub_core::costs::board`, the same view agent-web draws. `b`/`B` step the cut,
//! `w` the window, `/` types the query (the shared table's grammar), `s` sorts by the cut's next
//! column, `S` flips it, `x` clears; `o` opens the Grafana trends. Burn has one row per source
//! (each account's week, 5h window and day). Under it Consumers has one row per LLM
//! consumer (a runner with a priority, or a gateway key no runner names): `K` opens or folds it,
//! and it starts open when amber or red. Under them the token folds
//! (tokens.rs): `u` opens where the tokens go, `U` its window, `l` what Langfuse sees. The
//! Sections block is folded to its headline: `e` opens it, `t` steps its sort column and `T`
//! flips it. Spend charts the fleet's last 30 days and ranks the picked day's sessions: `,` and `.`
//! pick the day, `v` opens a session's own days, `y` opens the year, month and day rows.
//! The sections sit in inner tabs (`hub_core::layout`, Spend, Limits, Models, Budget); Spend opens
//! first, on the 24h fleet figure and the totals, with burn per session per day last. Left/Right switch
//! them, and a key for a section on another one switches to it. Budget is the one cash view
//! (`hub_core::budget`); every other figure here is list price.

use hub_core::burn::{self, Account, Burn};
use hub_core::costs::{self, Board, Costs};
use hub_core::display::fmt::usd_est;
use hub_core::fleet_cost::FleetCost;
use hub_core::gateway::Consumers;
use hub_core::layout;
use hub_core::pace_conf;
use hub_core::sections::{self, Block};
use hub_core::spend_history::{self, Bar, DayView, History};
use hub_core::table::Val;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::fit::{cell, clip_line, wrap, Cell, Table};
use crate::fmt::{clock, Palette};
use crate::innertabs;
use crate::tokens::{self, TokensView};

mod blocks;
use blocks::*;

pub struct CostsView {
    pub by: &'static str,
    pub window: &'static str,
    pub q: String,
    /// One of the cut's columns, or empty for its own order (the costliest first).
    pub sort: String,
    pub asc: bool,
    pub typing: Option<String>,
    /// The Sections block is open (it starts as its headline).
    pub sections_open: bool,
    /// The History section's year/month/day rows are open (the chart and the day's sessions
    /// always show).
    pub history_open: bool,
    /// The chart day picked, as days back from the newest (`,` and `.` step it); only once `snap`.
    pub day_back: usize,
    /// A chart day is picked; false is the live last 24h (the default when `fleet-cost.json` has
    /// session rows).
    pub snap: bool,
    /// The spend table's cut, an index of `spend_history::GROUPS` (`g` steps it).
    pub group: usize,
    /// The group opened in the table (`V`), empty when none.
    pub open_grp: String,
    /// The row highlighted in the table, 1-based: a group while they show, else a session, which
    /// opens its own days (`v` steps it, 0 highlights none).
    pub sess_at: usize,
    /// Rows the table last drew, so `v` wraps at the last one, and the names of its groups.
    pub sess_n: std::cell::Cell<usize>,
    pub grp_names: std::cell::RefCell<Vec<String>>,
    /// The board last read had a live day, so the first `,` steps from it to the newest chart day.
    pub live_seen: std::cell::Cell<bool>,
    /// One of the Sections columns, or empty for fleet-bench's order (the most gate hours first).
    pub ssort: String,
    pub sasc: bool,
    /// The tokens fold (`u`) and its window (`U`).
    pub tokens: TokensView,
    /// The Langfuse fold (`l`); None while it follows its amber state.
    pub langfuse: Option<bool>,
    /// The Consumers fold (`K`); None while it follows its amber state.
    pub consumers: Option<bool>,
    /// The inner tab shown (a `layout::Inner` id of Costs).
    pub inner: &'static str,
}

/// Costs' layout entry: its sections and inner tabs.
fn tab() -> &'static layout::Tab {
    layout::resolve("costs").expect("costs is a tab")
}

/// The inner tab a word names strictly: an inner id, or a section id for the one holding it.
fn inner_named(word: &str) -> Option<&'static str> {
    innertabs::named(tab(), word)
}

impl Default for CostsView {
    fn default() -> CostsView {
        CostsView {
            by: costs::DEFAULT_CUT,
            window: costs::DEFAULT_WINDOW,
            q: String::new(),
            sort: String::new(),
            asc: false,
            typing: None,
            sections_open: true,
            history_open: true,
            day_back: 0,
            snap: false,
            group: 0,
            open_grp: String::new(),
            sess_at: 0,
            sess_n: std::cell::Cell::new(0),
            grp_names: std::cell::RefCell::new(vec![]),
            live_seen: std::cell::Cell::new(false),
            ssort: String::new(),
            sasc: false,
            tokens: TokensView::default(),
            langfuse: None,
            consumers: None,
            inner: layout::inner_tab(tab(), None).map_or("", |i| i.id),
        }
    }
}

fn step<T: Copy + PartialEq>(list: &[T], at: T, back: bool) -> T {
    let i = list.iter().position(|x| *x == at).unwrap_or(0);
    let n = list.len();
    list[if back { (i + n - 1) % n } else { (i + 1) % n }]
}

/// A column's header, the same words agent-web's costs.js prints.
pub fn header(col: &str) -> &'static str {
    match col {
        "session" => "SESSION",
        "tool" => "TOOL",
        "skill" => "SKILL",
        "kind" => "KIND",
        "project" => "PROJECT",
        "harness" => "HARNESS",
        "model" => "MODEL",
        "runner" => "RUNNER",
        "sessions" => "SESS",
        "calls" => "CALLS",
        "tokens" => "TOKENS",
        "cost" => "COST",
        "share" => "OF TABLE",
        "landed" => "LANDED",
        "redo" => "REDO",
        "reverts" => "REV",
        "per_pr" => "$/PR",
        "src" => "SRC",
        _ => "",
    }
}

/// The section a key acts on, which `key` brings up and the page seeks to: the table's keys the
/// table, which sits under Spend's other sections, and `t`/`T` the Sections block.
pub fn key_section(code: KeyCode) -> Option<&'static str> {
    match code {
        KeyCode::Char('/' | 'b' | 'B' | 'w' | 's' | 'S') => Some("table"),
        KeyCode::Char('t' | 'T') => Some("sections"),
        _ => None,
    }
}

impl CostsView {
    pub fn is_default(&self) -> bool {
        self.typing.is_none()
            && self.q.is_empty()
            && self.sort.is_empty()
            && !self.asc
            && self.ssort.is_empty()
            && !self.sasc
            && self.day_back == 0
            && !self.snap
            && self.group == 0
            && self.open_grp.is_empty()
            && self.sess_at == 0
    }

    /// `hub --tab costs --q '<words>'`: a cut or window name sets it, `key=value` sets `by`, `w`
    /// or `q`, a section's name opens its fold (the page scrolls there), and any other word joins
    /// the query.
    pub fn open(&mut self, arg: &str) {
        let mut q = vec![];
        for word in arg.split(['&', ' ']).filter(|w| !w.is_empty()) {
            let (k, v) = word.split_once('=').unwrap_or(("", word));
            let named = if k.is_empty() { inner_named(v) } else { None };
            if let Some(id) = named {
                self.inner = id;
            }
            match k {
                "by" => self.by = costs::cut(v),
                "w" => self.window = costs::window(v).0,
                "q" => q.push(v.to_string()),
                "ssort" => self.ssort = v.to_string(),
                "sdir" => self.sasc = v == "asc",
                "back" => {
                    self.day_back = v.parse().unwrap_or(0);
                    self.snap = true;
                }
                "g" => {
                    self.group = spend_history::GROUPS
                        .iter()
                        .position(|g| *g == v)
                        .unwrap_or(0)
                }
                _ if word == "sections" => self.sections_open = true,
                _ if word == "spend" => self.history_open = true,
                _ if word == "tokens" => self.tokens.open = Some(true),
                _ if word == "langfuse" => self.langfuse = Some(true),
                _ if word == "consumers" => self.consumers = Some(true),
                _ if named.is_some() => {}
                _ if costs::CUTS.contains(&v) => self.by = costs::cut(v),
                _ if costs::WINDOWS.iter().any(|w| w.0 == v) => self.window = costs::window(v).0,
                _ => q.push(word.to_string()),
            }
        }
        if !q.is_empty() {
            self.q = q.join(" ");
        }
    }

    /// Show the inner tab holding `sec`; true when that was a switch, so the key that asked for
    /// its section opens it rather than folds it.
    fn reveal(&mut self, sec: &str) -> bool {
        let id = inner_named(sec).unwrap_or(self.inner);
        let switched = id != self.inner;
        self.inner = id;
        switched
    }

    /// One key; false leaves it to the page (digits, `r`, `o`, scrolling).
    pub fn key(&mut self, code: KeyCode) -> bool {
        if let Some(t) = self.typing.as_mut() {
            match code {
                KeyCode::Enter => self.q = self.typing.take().unwrap_or_default(),
                KeyCode::Esc => self.typing = None,
                KeyCode::Backspace => {
                    t.pop();
                }
                KeyCode::Char(c) => t.push(c),
                _ => {}
            }
            return true;
        }
        if let Some(sec) = key_section(code) {
            self.reveal(sec);
        }
        match code {
            KeyCode::Left | KeyCode::Right => {
                self.inner = innertabs::step(tab(), self.inner, code == KeyCode::Left);
            }
            KeyCode::Char('/') => self.typing = Some(self.q.clone()),
            KeyCode::Char(c @ ('b' | 'B')) => {
                self.by = step(&costs::CUTS, self.by, c == 'B');
                // Another cut has other columns, so the sort goes back to the cut's own.
                self.sort.clear();
            }
            KeyCode::Char('w') => {
                let names: Vec<&'static str> = costs::WINDOWS.iter().map(|w| w.0).collect();
                self.window = step(&names, self.window, false);
            }
            KeyCode::Char('s') => {
                let mut cols = vec![""];
                cols.extend(costs::columns(self.by));
                self.sort = step(&cols, self.sort.as_str(), false).to_string();
            }
            KeyCode::Char('S') => self.asc = !self.asc,
            KeyCode::Char('e') => {
                let moved = self.reveal("sections");
                self.sections_open = moved || !self.sections_open;
            }
            KeyCode::Char('t') => {
                let mut cols = vec![""];
                cols.extend(<sections::Section as hub_core::table::Row>::COLUMNS);
                self.ssort = step(&cols, self.ssort.as_str(), false).to_string();
                // A new column starts descending, as a header click does on the web.
                self.sasc = false;
            }
            KeyCode::Char('T') => self.sasc = !self.sasc,
            KeyCode::Char('x') => {
                let (by, window, open) = (self.by, self.window, self.sections_open);
                let (history_open, inner) = (self.history_open, self.inner);
                let (tokens, langfuse) = (std::mem::take(&mut self.tokens), self.langfuse);
                *self = CostsView {
                    by,
                    window,
                    sections_open: open,
                    history_open,
                    inner,
                    tokens,
                    langfuse,
                    ..CostsView::default()
                };
            }
            KeyCode::Esc if !self.is_default() => {
                self.key(KeyCode::Char('x'));
            }
            _ => return false,
        }
        true
    }

    /// The folds' keys: `K` folds or opens Consumers (None when there is no Consumers data), `u` where the tokens go, `U`
    /// switches its window, `i` opens its next tool's rows, `l` opens or folds what Langfuse sees. None leaves the key to `key`;
    /// Some carries the section to scroll to (a fold that opened), or None for one that shut.
    pub fn fold(
        &mut self,
        code: KeyCode,
        t: Option<&hub_core::tokens::Tokens>,
        consumers: Option<&str>,
    ) -> Option<Option<&'static str>> {
        if self.typing.is_some() {
            return None;
        }
        // The spend table: the picked day, its cut, the group opened and the row highlighted.
        match code {
            KeyCode::Char(',') => {
                self.reveal("sessions");
                if self.snap || !self.live_seen.get() {
                    self.day_back = (self.day_back + 1).min(spend_history::CHART_DAYS - 1);
                } else {
                    // from the live day to the newest chart day
                    self.snap = true;
                    self.day_back = 0;
                }
                self.sess_at = 0;
                return Some(Some("sessions"));
            }
            KeyCode::Char('.') => {
                self.reveal("sessions");
                if self.day_back == 0 {
                    // from the newest chart day back to the live one
                    self.snap = false;
                } else {
                    self.day_back -= 1;
                }
                self.sess_at = 0;
                return Some(Some("sessions"));
            }
            // `g` still scrolls to the top on the other inner tabs.
            KeyCode::Char('g') if self.inner == "spend" => {
                self.group = (self.group + 1) % spend_history::GROUPS.len();
                self.open_grp.clear();
                self.sess_at = 0;
                return Some(Some("sessions"));
            }
            KeyCode::Char('V') => {
                if self.reveal("sessions") {
                    return Some(Some("sessions"));
                }
                // The total row (nothing highlighted) closes the open group; a group row opens it.
                let name = self
                    .sess_at
                    .checked_sub(1)
                    .and_then(|i| self.grp_names.borrow().get(i).cloned());
                self.open_grp = name.unwrap_or_default();
                self.sess_at = 0;
                return Some(Some("sessions"));
            }
            KeyCode::Char('v') => {
                // A switch only shows the table: its row count is unknown until Spend draws.
                if self.reveal("sessions") {
                    return Some(Some("sessions"));
                }
                self.sess_at = (self.sess_at + 1) % (self.sess_n.get() + 1);
                return Some(Some("sessions"));
            }
            _ => {}
        }
        // A fold key for a section on another inner tab switches there and opens the fold.
        if code == KeyCode::Char('y') {
            let moved = self.reveal("spend");
            self.history_open = moved || !self.history_open;
            return Some(self.history_open.then_some("spend"));
        }
        if code == KeyCode::Char('K') {
            consumers?;
            let moved = self.reveal("consumers");
            let open = moved || !consumers_open(self.consumers);
            self.consumers = Some(open);
            return Some(open.then_some("consumers"));
        }
        let t = t?;
        match code {
            KeyCode::Char('u') => {
                let moved = self.reveal("tokens");
                let open = moved || !self.tokens.is_open(Some(t));
                self.tokens.open = Some(open);
                Some(open.then_some("tokens"))
            }
            KeyCode::Char('U') => {
                self.reveal("tokens");
                self.tokens.day = !self.tokens.day;
                Some(None)
            }
            KeyCode::Char('i') => {
                let moved = self.reveal("tokens");
                self.tokens.open = Some(true);
                self.tokens.part = self.tokens.next_part(self.tokens.split(t));
                Some(moved.then_some("tokens"))
            }
            KeyCode::Char('l') => {
                let moved = self.reveal("langfuse");
                let open = moved || !tokens::langfuse_open(self.langfuse);
                self.langfuse = Some(open);
                Some(open.then_some("langfuse"))
            }
            _ => None,
        }
    }

    /// Whether a live last-24h day with session rows exists: the one `day_view` shows by default.
    fn has_live(c: &Costs) -> bool {
        c.live.as_ref().is_some_and(|d| !d.sessions.is_empty())
    }

    /// The chart day `,` and `.` picked: `day_back` days before the newest. Empty is the live last
    /// 24h while there is one and no day is picked (`day_view` reads empty that way).
    fn picked<'a>(&self, c: &'a Costs) -> &'a str {
        if Self::has_live(c) && !self.snap {
            return "";
        }
        let chart = &c.history.chart;
        chart
            .len()
            .checked_sub(1 + self.day_back)
            .and_then(|i| chart.get(i))
            .map_or("", |b| b.key.as_str())
    }

    pub fn board(&self, c: &Costs) -> Board {
        let dir = if self.asc { "asc" } else { "desc" };
        let sdir = if self.sasc { "asc" } else { "desc" };
        self.live_seen.set(Self::has_live(c));
        let day = self.picked(c);
        let group = spend_history::GROUPS[self.group % spend_history::GROUPS.len()];
        // The highlighted session is the `sess_at`th row of the day's own table; while the groups
        // show, `sess_at` highlights a group instead, so no session is opened.
        let sid = self.sess_at.checked_sub(1).and_then(|i| {
            let pick = spend_history::Pick {
                day,
                group,
                in_group: &self.open_grp,
                ..Default::default()
            };
            spend_history::day_view(&c.spend_days, c.live.as_ref(), &pick)
                .rows
                .get(i)
                .map(|r| r.sid.clone())
        });
        let pick = spend_history::Pick {
            day,
            sid: sid.as_deref().unwrap_or(""),
            group,
            in_group: &self.open_grp,
            ..Default::default()
        };
        costs::board(
            c,
            self.by,
            self.window,
            &self.q,
            &self.sort,
            dir,
            hub_core::table::Keys {
                sort: &self.ssort,
                dir: sdir,
                ..Default::default()
            },
            &pick,
        )
    }

    /// The page, and where each of its sections starts (layout.rs's Costs sections, for `seek`):
    /// the strip first, then the sections of the inner tab shown.
    pub fn lines(
        &self,
        c: &Costs,
        p: Palette,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let b = self.board(c);
        let mut out = vec![innertabs::strip(tab(), self.inner, &b.amber, p, w)];
        let mut at: Vec<(&'static str, usize)> = vec![];
        let shown = layout::inner_tab(tab(), Some(self.inner)).map_or(&[][..], |i| i.sections);
        for sec in shown {
            at.push((*sec, out.len()));
            match *sec {
                "burn" => out.extend(burn(&b.burn, p, w)),
                "allowance" => out.extend(allowance(&b.pace, &b.burn, p, w)),
                "pace" => out.extend(pace_config(&b.pace, p, w)),
                "consumers" => {
                    let open = consumers_open(self.consumers);
                    out.extend(consumers(&b.consumers, open, p, w))
                }
                "sessions" => {
                    out.extend(day_table(&b.day, &b.fleet_cost, self.sess_at, p, w));
                    // `v` steps the groups while they show, else the sessions.
                    let rows = if b.day.table.is_some() {
                        b.day.rows.len().min(SESS_ROWS)
                    } else {
                        b.day.groups.len()
                    };
                    self.sess_n.set(rows);
                    *self.grp_names.borrow_mut() =
                        b.day.groups.iter().map(|g| g.name.clone()).collect();
                }
                "spend" => {
                    out.extend(history(&b.history, self.history_open, p, w));
                    if b.history.why.is_none() {
                        out.extend(spend_chart(&b.history.chart, self.picked(c), p, w));
                        out.extend(history_rows(&b.history, self.history_open, p, w));
                    }
                }
                "totals" => self.totals(&b, p, now, w, &mut out),
                "table" => self.table_section(&b, p, w, &mut out),
                "tokens" => out.extend(tokens::tokens(b.tokens.as_ref(), &self.tokens, p, now, w)),
                "langfuse" => {
                    out.extend(tokens::langfuse(b.tokens.as_ref(), self.langfuse, p, w));
                    if b.tokens.is_some() {
                        out.push(Line::raw(""));
                    }
                }
                "sections" => out.extend(sections(&b.sections, self.sections_open, p, w)),
                "budget" => out.extend(budget(&b.budget, p, now, w)),
                _ => {}
            }
        }
        (out, at)
    }

    /// The 24h fleet figure, the window tiles and what each source says: Spend's head.
    fn totals(&self, b: &Board, p: Palette, now: i64, w: usize, out: &mut Vec<Line<'static>>) {
        out.push(clip_line(fleet_head(&b.fleet_cost, p, now), w));
        out.push(clip_line(Line::from(tiles(b, p)), w));
        out.push(clip_line(Line::from(direct(b, p)), w));
        out.push(clip_line(Line::from(sources(b, p)), w));
        for e in &b.errors {
            out.push(clip_line(Line::styled(e.clone(), p.warn()), w));
        }
        if let Some(note) = b.unpriced {
            out.push(clip_line(Line::styled(note, p.warn()), w));
        }
        out.push(Line::raw(""));
    }

    /// The window and cut bars over the table.
    fn switches(&self, b: &Board, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
        let bar = |name: &str, all: &[&'static str], on: &str, key: &str| {
            let mut s = vec![Span::styled(format!("{name}: "), p.dim())];
            for x in all {
                s.push(if *x == on {
                    Span::styled(format!("[{x}]"), p.head())
                } else {
                    Span::raw(format!(" {x} "))
                });
            }
            s.push(Span::styled(format!("  {key}"), p.dim()));
            clip_line(Line::from(s), w)
        };
        out.push(bar("window", &b.windows, &b.window, "w"));
        out.push(bar("by", b.cuts, &b.by, "b/B"));
    }

    /// The query line, the rows and the notes under them.
    fn table_section(&self, b: &Board, p: Palette, w: usize, out: &mut Vec<Line<'static>>) {
        self.switches(b, p, w, out);
        let mut st = vec![];
        if let Some(t) = &self.typing {
            st.push(Span::styled(format!("/{t}_"), p.head()));
        } else if !self.q.is_empty() {
            st.push(Span::raw(format!("/{}", self.q)));
        }
        st.push(Span::styled(
            format!(
                "{}{} of {}, {}",
                if st.is_empty() { "" } else { "    " },
                b.table.shown,
                b.table.total,
                hub_core::display::fmt::usd_opt(b.unpriced.is_none().then_some(b.shown_usd))
            ),
            p.dim(),
        ));
        out.push(clip_line(Line::from(st), w));
        if b.rows.is_empty() {
            let why = if b.table.total > 0 {
                "nothing matches the query (x clears)"
            } else {
                "nothing spent in this window"
            };
            out.push(Line::styled(why, p.dim()));
        } else {
            out.extend(table(b, p, w));
        }
        out.push(clip_line(
            Line::styled(format!("rows: {}", b.source), p.dim()),
            w,
        ));
        if matches!(b.by.as_str(), "model" | "harness") {
            let d = b.eval_days.map_or(String::new(), |d| format!(" over {d}d"));
            out.push(clip_line(
                Line::styled(
                    format!(
                        "LANDED, REDO, REV and $/PR are fleet-bench models{d}, per family (opus), queue items only"
                    ),
                    p.dim(),
                ),
                w,
            ));
        }
        out.push(Line::styled("trends: o opens Grafana", p.dim()));
    }
}

/// Consumers starts open like every section (dashboards rule 4); the reader's `K` wins after that.
fn consumers_open(set: Option<bool>) -> bool {
    set.unwrap_or(true)
}

/// Cells of the usage bar, brackets apart.
const BAR_CELLS: usize = 10;

/// The Allowance section: the burn allowance in force, what it lets through, and its schedule.
/// Read-only here: a window is set and ended in agent-web or with `pace-conf`.
fn allowance(v: &pace_conf::View, b: &Burn, p: Palette, w: usize) -> Vec<Line<'static>> {
    let dim = |s: &str| Span::styled(s.to_string(), p.dim());
    let Some(a) = &v.allowance else {
        let why = v.error.clone().unwrap_or_else(|| "no pace config".into());
        return vec![
            clip_line(
                Line::from(vec![dim("ALLOWANCE  "), Span::styled(why, p.bad())]),
                w,
            ),
            Line::raw(""),
        ];
    };
    let rate = |n: Option<f64>| n.map_or("-".to_string(), |n| format!("{n:.2}"));
    let style = match a.level {
        "bad" => p.bad(),
        "warn" => p.warn(),
        _ => p.good(),
    };
    let mut out = vec![clip_line(
        Line::from(vec![
            dim("ALLOWANCE  "),
            Span::raw(format!(
                "{} ({}), default {}",
                a.in_force, a.source, a.default
            )),
        ]),
        w,
    )];
    let spare = a
        .spare
        .map_or(String::new(), |n| format!(", {n} spare sessions"));
    out.push(clip_line(
        Line::from(vec![
            dim("LETS THROUGH  "),
            Span::styled(format!("{}/h now", rate(a.burn)), style),
            Span::raw(format!(
                " against {}/h sustainable and {}/h allowed{spare}",
                rate(a.sustain),
                rate(a.allowed)
            )),
        ]),
        w,
    ));
    let wrote = a.as_of.map_or(b.no_data.clone(), |t| clock(t, b.at));
    let lag = if a.lagging {
        format!("claude-acct's figures are for the allowance before this one (wrote them {wrote}); they catch up on its next run")
    } else if a.as_of.is_some() {
        format!("claude-acct wrote the figures {wrote}; a change shows there on its next run")
    } else {
        wrote
    };
    for l in wrap(&[format!("{lag}."), a.note.to_string()], " ", w) {
        out.push(clip_line(Line::styled(l, p.dim()), w));
    }
    let rows = a
        .rows
        .iter()
        .map(|r| {
            let state = match r.state {
                "In force" => p.good(),
                _ => p.dim(),
            };
            vec![
                format!("{}%", r.value).into(),
                r.from.clone().into(),
                r.until.clone().into(),
                r.by.clone().into(),
                cell(r.state, state),
            ]
        })
        .collect();
    out.extend(
        Table {
            header: vec!["ALLOWANCE", "FROM", "UNTIL", "BY", "STATE"],
            rows,
            keep: vec![0, 4, 1, 2, 3],
            right: vec![0],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(clip_line(
        Line::styled(
            "Set or end a window in agent-web (Costs, Limits) or with `pace-conf`.",
            p.dim(),
        ),
        w,
    ));
    out.push(Line::raw(""));
    out
}

/// The Pace config section: every pace.conf key, its value and where it came from.
fn pace_config(v: &pace_conf::View, p: Palette, w: usize) -> Vec<Line<'static>> {
    if v.keys.is_empty() {
        let why = v.error.clone().unwrap_or_else(|| "no pace config".into());
        return vec![
            clip_line(
                Line::from(vec![
                    Span::styled("PACE CONFIG  ".to_string(), p.dim()),
                    Span::styled(why, p.bad()),
                ]),
                w,
            ),
            Line::raw(""),
        ];
    }
    let rows = v
        .keys
        .iter()
        .map(|k| {
            let source = if k.source == "default" {
                p.dim()
            } else {
                Style::new()
            };
            vec![
                cell(k.key.clone(), p.head()),
                k.value.clone().into(),
                cell(k.source.clone(), source),
                k.default.clone().into(),
                if k.editable { "yes" } else { "" }.to_string().into(),
            ]
        })
        .collect();
    let mut out = vec![clip_line(
        Line::styled(format!("PACE CONFIG  {} keys", v.keys.len()), p.dim()),
        w,
    )];
    out.extend(
        Table {
            header: vec!["KEY", "VALUE", "SOURCE", "DEFAULT", "SETTABLE"],
            rows,
            keep: vec![0, 1, 2, 3, 4],
            right: vec![1, 3],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.push(Line::raw(""));
    out
}

/// Session rows the day's table draws in 80 columns; the web table has the rest under its query.
const SESS_ROWS: usize = 12;
/// Rows of the day chart, each worth an eighth of a row per block step.
const CHART_ROWS: usize = 6;

/// The `CHART_DAYS` bars, one column each with a space between, tallest at full height; the
/// billed part of a bar in the normal colour, the estimated part dim, a day with no figure as a
/// gap mark, and the picked day `sel` highlighted with its figure under the axis.
fn spend_chart(bars: &[Bar], sel: &str, p: Palette, w: usize) -> Vec<Line<'static>> {
    if bars.iter().all(|b| b.usd.is_none()) {
        return vec![];
    }
    let max = bars
        .iter()
        .filter_map(|b| b.usd)
        .fold(0.0, f64::max)
        .max(0.01);
    let step = if w >= 2 * bars.len() + 9 { 2 } else { 1 };
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled("  $/DAY, LAST 30 DAYS  ", p.head()),
            Span::styled(", and . pick a day   v opens a session", p.dim()),
        ]),
        w,
    )];
    const BLOCKS: [char; 9] = [
        ' ', '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}', '\u{2587}',
        '\u{2588}',
    ];
    for row in (0..CHART_ROWS).rev() {
        let axis = if row == CHART_ROWS - 1 {
            format!("{:>7} ", usd_est(max))
        } else {
            " ".repeat(8)
        };
        let mut spans = vec![Span::styled(axis, p.dim())];
        for b in bars {
            let units = |v: f64| v / max * CHART_ROWS as f64;
            let total = units(b.usd.unwrap_or(0.0));
            let mut fill = ((total - row as f64).clamp(0.0, 1.0) * 8.0).round() as usize;
            // A priced day too small to round to a block still shows, never as a gap or $0.
            if row == 0 && fill == 0 && b.usd.is_some_and(|u| u > 0.0) {
                fill = 1;
            }
            let ch = if b.usd.is_none() && row == 0 {
                '.'
            } else {
                BLOCKS[fill]
            };
            let style = if b.key == sel {
                p.sel()
            } else if units(b.measured) >= row as f64 + 0.5 {
                Style::new()
            } else {
                p.dim()
            };
            spans.push(Span::styled(ch.to_string(), style));
            if step == 2 {
                spans.push(Span::raw(" "));
            }
        }
        out.push(clip_line(Line::from(spans), w));
    }
    let first = bars.first().map_or("", |b| b.label.as_str());
    let last = bars.last().map_or("", |b| b.label.as_str());
    let span = step * bars.len();
    out.push(clip_line(
        Line::styled(
            format!(
                "{}{first}{}{last}",
                " ".repeat(8),
                " ".repeat(span.saturating_sub(first.len() + last.len() + 1))
            ),
            p.dim(),
        ),
        w,
    ));
    if let Some(b) = bars.iter().find(|b| b.key == sel) {
        out.push(clip_line(Line::raw(format!("  {}", b.tip)), w));
    }
    out
}

/// A share as a whole percent; one that rounds to 0 but is not 0 reads "<1%", so a priced row never looks free.
fn pct_text(v: f64) -> String {
    if v > 0.0 && v <= 0.5 {
        "<1%".into()
    } else {
        format!("{v:.0}%")
    }
}

/// A row of the group table: the day's total, a group, or the opened group.
fn tot_cells(t: &spend_history::Tot, style: Style) -> Vec<Cell> {
    vec![
        cell(t.name.clone(), style),
        cell(t.sessions.to_string(), style),
        cell(usd_est(t.cost), style),
        cell(pct_text(t.share), style),
        cell(usd_est(t.per_session), style),
        cell(pct_text(t.est), style),
    ]
}

/// The spend table of the day shown (the live last 24h until a chart day is picked): the day's
/// total row on top, then its groups, or its sessions under the opened group's row. `at`
/// highlights a row. The coverage words and the foot are the fleet figure's (`f`).
fn day_table(d: &DayView, f: &FleetCost, at: usize, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if let Some(why) = &d.why {
        out.push(clip_line(
            Line::styled(format!("  SPEND TABLE  {why}"), p.dim()),
            w,
        ));
        out.push(Line::raw(""));
        return out;
    }
    out.push(clip_line(
        Line::from(vec![
            Span::styled("  SPEND TABLE  ", p.head()),
            Span::raw(d.head.clone()),
        ]),
        w,
    ));
    let cuts: Vec<Span> = d
        .cuts
        .iter()
        .flat_map(|c| {
            let style = if *c == d.group { p.sel() } else { p.dim() };
            [Span::styled(c.to_string(), style), Span::raw(" ")]
        })
        .collect();
    let mut keys = vec![Span::styled("  group ", p.dim())];
    keys.extend(cuts);
    keys.push(Span::styled(
        " g cuts, , . day, v row, V opens a group",
        p.dim(),
    ));
    out.push(clip_line(Line::from(keys), w));
    let tot_head = vec!["name", "sess", "cost", "of day", "$/sess", "est."];
    let tot_table = |rows: Vec<Vec<Cell>>| {
        Table {
            header: tot_head.clone(),
            rows,
            keep: vec![0, 2, 3, 1, 4, 5],
            right: vec![1, 2, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head())
    };
    let total = d.total.as_ref().map(|t| tot_cells(t, Style::new()));
    if d.table.is_none() {
        let mut rows: Vec<Vec<Cell>> = total.into_iter().collect();
        rows.extend(
            d.groups
                .iter()
                .enumerate()
                .map(|(i, g)| tot_cells(g, if i + 1 == at { p.sel() } else { Style::new() })),
        );
        out.extend(tot_table(rows));
    } else {
        // the total row stays on top of the sessions, with the opened group's row under it
        let mut rows: Vec<Vec<Cell>> = total.into_iter().collect();
        rows.extend(d.open.iter().map(|o| tot_cells(o, p.sel())));
        out.extend(tot_table(rows));
        let rows = d
            .rows
            .iter()
            .take(SESS_ROWS)
            .enumerate()
            .map(|(i, r)| {
                let style = if i + 1 == at { p.sel() } else { Style::new() };
                let opt = |s: &Option<String>| s.clone().unwrap_or_default();
                vec![
                    cell(r.session.clone(), style),
                    cell(r.who.clone(), style),
                    cell(opt(&r.project), style),
                    cell(opt(&r.harness), style),
                    cell(usd_est(r.cost), style),
                    cell(pct_text(r.share), style),
                    cell(pct_text(r.est), style),
                    cell(r.days.to_string(), style),
                ]
            })
            .collect();
        out.extend(
            Table {
                header: vec![
                    "session", "who", "project", "harness", "cost", "of day", "est.", "days",
                ],
                rows,
                keep: vec![0, 4, 5, 1, 2, 3, 6, 7],
                right: vec![4, 5, 6, 7],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
        let past = d.rows.len().saturating_sub(SESS_ROWS) + d.more;
        if past > 0 {
            out.push(Line::styled(
                format!("+{past} more sessions; the web table (#costs/spend) shows up to 50"),
                p.dim(),
            ));
        }
    }
    if !d.outside.is_empty() {
        out.push(clip_line(
            Line::styled(format!("  {}", d.outside), p.dim()),
            w,
        ));
    }
    if f.why.is_none() {
        if d.live {
            out.push(clip_line(Line::styled(f.coverage.clone(), p.dim()), w));
            for u in &f.unpriced {
                let words: Vec<&str> = u.split(' ').collect();
                for l in wrap(&words, " ", w.saturating_sub(2)) {
                    out.push(clip_line(Line::styled(format!("  {l}"), p.warn()), w));
                }
            }
        }
        let foot: Vec<&str> = f.foot.split(' ').collect();
        for l in wrap(&foot, " ", w) {
            out.push(clip_line(Line::styled(l, p.dim()), w));
        }
    }
    if let Some(s) = &d.series {
        let max = s
            .bars
            .iter()
            .filter_map(|b| b.usd)
            .fold(0.0, f64::max)
            .max(0.01);
        let line: String = s
            .bars
            .iter()
            .map(|b| match b.usd {
                None => '.',
                Some(v) => [
                    '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}',
                    '\u{2587}', '\u{2588}',
                ][((v / max) * 7.0).round() as usize],
            })
            .collect();
        out.push(clip_line(
            Line::from(vec![
                Span::styled(format!("  {}  ", s.session), p.head()),
                Span::raw(line),
                Span::styled(format!("  {} in 30 days", s.total), p.dim()),
            ]),
            w,
        ));
    }
    out.push(Line::raw(""));
    out
}

/// The whole fleet's 24h figure, the first line of Spend's totals: `hub_core::fleet_cost`'s
/// total, its measured and estimated parts and its age, or why there is none.
fn fleet_head(f: &FleetCost, p: Palette, now: i64) -> Line<'static> {
    let title = Span::styled("FLEET 24H ", p.head());
    if let Some(why) = &f.why {
        return Line::from(vec![title, Span::styled(why.clone(), p.warn())]);
    }
    let as_of = f.as_of.map_or("-".into(), |t| clock(t, now));
    let (age, style) = if f.stale {
        (format!("STALE, as of {as_of}"), p.warn())
    } else {
        (format!("as of {as_of}"), p.dim())
    };
    Line::from(vec![
        title,
        Span::raw(format!("about {}  ", f.usd)),
        Span::styled(
            format!("API cash {}  sub burn {}  ", f.cash, f.burn),
            p.dim(),
        ),
        Span::styled(age, style),
    ])
}

/// This month's cash by bill: `hub_core::budget` builds every row and word, this draws them.
fn budget(b: &hub_core::budget::Budget, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let title = Span::styled("BUDGET  ", p.head());
    if let Some(why) = &b.why {
        return vec![
            clip_line(
                Line::from(vec![title, Span::styled(why.clone(), p.warn())]),
                w,
            ),
            Line::raw(""),
        ];
    }
    let as_of = b.as_of.map_or("-".into(), |t| clock(t, now));
    // STALE leads, so a narrow screen clips the month, never the warning.
    let mut head = vec![title];
    if b.stale {
        head.push(Span::styled(format!("STALE, as of {as_of}  "), p.warn()));
    }
    head.push(Span::styled(format!("{}  ", b.month), p.dim()));
    head.push(Span::raw(format!(
        "{} so far  {} by month end  ",
        b.spent, b.projected
    )));
    head.push(Span::styled(format!("caps {}", b.caps), p.dim()));
    if !b.stale {
        head.push(Span::styled(format!("  as of {as_of}"), p.dim()));
    }
    let mut out = vec![clip_line(Line::from(head), w)];
    if !b.partial.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!("partial, not counted: {}", b.partial.join(", ")),
                p.warn(),
            ),
            w,
        ));
    }
    if !b.needs.is_empty() {
        out.push(clip_line(
            Line::styled(format!("NEEDS LOOK {}", b.needs.len()), p.warn()),
            w,
        ));
        for n in &b.needs {
            let words: Vec<&str> = n.split(' ').collect();
            for l in wrap(&words, " ", w.saturating_sub(2)) {
                out.push(clip_line(Line::styled(format!("  {l}"), p.warn()), w));
            }
        }
    }
    // Each group's heading row (its name and our cash in it), then its bills.
    let mut rows = vec![];
    for g in &b.groups {
        rows.push(vec![
            cell(g.name.to_uppercase(), p.head()),
            Cell::from(""),
            Cell::from(""),
            cell(g.spent.clone(), p.head()),
            cell(g.month.clone(), p.head()),
            Cell::from(""),
        ]);
        for x in &g.bills {
            let s = if x.status == "ok" {
                Style::new()
            } else {
                p.warn()
            };
            rows.push(vec![
                cell(format!("  {}", x.name), s),
                cell(x.kind.clone(), p.dim()),
                x.cap.clone().into(),
                cell(x.spent.clone(), s),
                x.month.clone().into(),
                cell(x.note.text().to_string(), p.dim()),
            ]);
        }
    }
    out.extend(
        Table {
            header: vec!["BILL", "KIND", "CAP", "SO FAR", "MONTH EST", "NOTE"],
            rows,
            keep: vec![0, 3, 4, 2, 5, 1],
            flex: Some(5),
            flexmin: 12,
            right: vec![2, 3, 4],
            ..Table::default()
        }
        .fit(w, p.head()),
    );
    let project: Vec<String> = b
        .by_project
        .iter()
        .map(|c| format!("{} {}", c.name, c.usd))
        .collect();
    for (head, items) in [
        ("BY PROJECT  ", project),
        ("BY LANE     ", b.by_lane.clone()),
    ] {
        for (i, l) in wrap(&items, "  ", w.saturating_sub(head.len()))
            .into_iter()
            .enumerate()
        {
            let lead = if i == 0 {
                head.to_string()
            } else {
                " ".repeat(head.len())
            };
            out.push(clip_line(
                Line::from(vec![Span::styled(lead, p.head()), Span::raw(l)]),
                w,
            ));
        }
    }
    let foot: Vec<&str> = b.foot.split(' ').collect();
    for l in wrap(&foot, " ", w) {
        out.push(clip_line(Line::styled(l, p.dim()), w));
    }
    out.push(Line::raw(""));
    out
}

/// The 7d and 30d spend from their nightly days.
fn tiles(b: &Board, p: Palette) -> Vec<Span<'static>> {
    let mut s = vec![];
    for t in &b.totals {
        let label = format!("{} ", t.window.to_uppercase());
        let style = if t.window == b.window {
            p.head()
        } else {
            p.dim()
        };
        s.push(Span::styled(label, style));
        if t.days == 0 {
            s.push(Span::styled(
                format!("- no nightly day in {}  ", t.window),
                p.warn(),
            ));
            continue;
        }
        s.push(Span::raw(format!(
            "{} ",
            hub_core::display::fmt::usd_opt(Some(t.usd))
        )));
        let through = t.through.get(5..).unwrap_or(&t.through);
        s.push(Span::styled(
            format!("({}d to {through})  ", t.days),
            p.dim(),
        ));
    }
    s.push(Span::styled(b.totals_note, p.dim()));
    s
}

/// Direct Lazer use with what it cannot see beside it, so a low figure never reads as all of it.
fn direct(b: &Board, p: Palette) -> Vec<Span<'static>> {
    let d = &b.direct;
    let mut s = vec![
        Span::styled("DIRECT ", p.dim()),
        Span::raw(hub_core::display::fmt::usd_opt(Some(d.usd))),
    ];
    if d.unpriced > 0 {
        s.push(Span::styled(format!(" +{} unpriced", d.unpriced), p.warn()));
    }
    s.push(Span::styled(format!("  {}", d.note), p.dim()));
    s
}

fn sources(b: &Board, p: Palette) -> Vec<Span<'static>> {
    let mut s = vec![Span::styled("as of: ", p.dim())];
    for (i, src) in b.sources.iter().enumerate() {
        let when = src.as_of.map_or(hub_core::reading::NO_DATA.into(), |t| {
            crate::fmt::clock(t, b.at)
        });
        let text = format!("{}{} {when}", if i == 0 { "" } else { "  " }, src.name);
        s.push(if src.stale {
            Span::styled(text, p.warn())
        } else {
            Span::styled(text, p.dim())
        });
    }
    s
}

fn text(v: Val) -> String {
    match v {
        Val::Text(t) => t,
        Val::Num(n) => format!("{n}"),
        Val::None => "-".into(),
    }
}

/// One cell as both surfaces print it.
pub fn show(l: &costs::Line, col: &str) -> String {
    use hub_core::table::Row;
    match col {
        "cost" => hub_core::display::fmt::usd_opt(Some(l.cost)),
        "per_pr" => hub_core::display::fmt::usd_opt(l.per_pr),
        "tokens" => hub_core::display::fmt::tokens(l.tokens),
        "share" => format!("{:.0}%", l.share * 100.0),
        "landed" => l.landed.map_or("-".into(), |x| format!("{x:.2}")),
        "session" => l
            .session
            .as_deref()
            .map_or("-".into(), |s| s.chars().take(8).collect()),
        c => text(l.val(c)),
    }
}

fn table(b: &Board, p: Palette, w: usize) -> Vec<Line<'static>> {
    let cols = b.columns;
    let shown = b.rows.len().min(hub_core::layout::FOLD_ROWS);
    let rows: Vec<Vec<Cell>> = b.rows[..shown]
        .iter()
        .map(|l| {
            cols.iter()
                .map(|c| {
                    let t = if b.unpriced.is_some() && matches!(*c, "cost" | "share") {
                        "-".to_string()
                    } else {
                        show(l, c)
                    };
                    if *c == "src" && t == "mixed" {
                        cell(t, p.warn())
                    } else {
                        t.into()
                    }
                })
                .collect()
        })
        .collect();
    let at = |k: &str| cols.iter().position(|c| *c == k);
    let num = [
        "sessions", "calls", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr",
    ];
    // The key column and its cost never drop; the evaluation goes before the share.
    let order = [
        "session", "tool", "skill", "kind", "project", "harness", "model", "runner", "cost",
        "landed", "per_pr", "sessions", "calls", "share", "tokens", "redo", "reverts", "src",
    ];
    let mut keep: Vec<usize> = vec![0];
    keep.extend(order.iter().filter_map(|k| at(k)).filter(|i| *i != 0));
    let mark = cols.iter().position(|c| *c == b.table.sort).map(|i| {
        (
            i,
            if b.table.dir == hub_core::table::Dir::Asc {
                " ^"
            } else {
                " v"
            },
        )
    });
    let mut out = Table {
        header: cols.iter().map(|c| header(c)).collect(),
        rows,
        keep,
        flex: None,
        flexmin: 0,
        flexkeep: false,
        right: num.iter().filter_map(|k| at(k)).collect(),
        cap: [
            ("model", 22),
            ("project", 20),
            ("runner", 22),
            ("tool", 28),
            ("skill", 28),
        ]
        .iter()
        .filter_map(|(k, n)| at(k).map(|i| (i, *n)))
        .collect(),
        mark,
    }
    .fit(w, p.head());
    if let Some(more) = crate::fmt::older(b.rows.len(), shown, p) {
        out.push(more);
    }
    out
}

#[cfg(test)]
mod tests;
