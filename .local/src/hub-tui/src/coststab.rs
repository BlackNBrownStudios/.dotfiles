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
//! The sections sit in inner tabs (`hub_core::layout`, Spend, Limits, Tokens, Budget); Spend opens
//! first, on the 24h fleet figure and the totals, with burn per session per day last. Left/Right switch
//! them, and a key for a section on another one switches to it. Budget is the one cash view
//! (`hub_core::budget`); every other figure here is list price.

use hub_core::costs::{self, Board, Costs};
use hub_core::layout;
use hub_core::sections;
use hub_core::spend_history;
use ratatui::crossterm::event::KeyCode;
use ratatui::text::Line;

use crate::fmt::Palette;
use crate::innertabs;
use crate::pagedraw;
use crate::tokens::TokensView;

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

/// Costs' id in the layout: its sections and inner tabs.
const TAB: &str = "costs";

/// The inner tab a word names strictly: an inner id, or a section id for the one holding it.
fn inner_named(word: &str) -> Option<&'static str> {
    innertabs::named(innertabs::of(TAB), word)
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
            inner: innertabs::first(TAB),
        }
    }
}

fn step<T: Copy + PartialEq>(list: &[T], at: T, back: bool) -> T {
    let i = list.iter().position(|x| *x == at).unwrap_or(0);
    let n = list.len();
    list[if back { (i + n - 1) % n } else { (i + 1) % n }]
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
                self.inner = innertabs::step_key(TAB, self.inner, code);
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
            let open = moved || !self.consumers.unwrap_or(true);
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
                let open = moved || !self.langfuse.unwrap_or(true);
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
        let mut b = costs::board(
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
        );
        // The section tables under their default views, as agent-web sends them with no keys,
        // so the page reads the same rows in both hubs.
        let (k, per) = (hub_core::table::Keys::default(), layout::FOLD_ROWS);
        b.budget.view(k, per);
        b.day.view_groups(k, per);
        b.history.view(k, per);
        b.burn.view(k, per);
        b.cpu.view(k, per);
        if let Some(t) = b.tokens.as_mut() {
            t.view(k, k, per);
        }
        b
    }

    /// The page, and where each of its sections starts (layout.rs's Costs sections, for `seek`):
    /// the strip first, then the sections of the inner tab shown, drawn from
    /// `hub_core::costs::page`, the description agent-web draws too.
    pub fn lines(
        &self,
        c: &Costs,
        p: Palette,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let b = self.board(c);
        // `v` steps the groups while they show, else the sessions.
        let rows = if b.day.table.is_some() {
            b.day.rows.len().min(layout::FOLD_ROWS)
        } else {
            b.day.groups.len()
        };
        self.sess_n.set(rows);
        *self.grp_names.borrow_mut() = b.day.groups.iter().map(|g| g.cut_value.clone()).collect();
        let opts = costs::Opts {
            tok_day: self.tokens.day,
            tok_open: (1..=self.tokens.part.len())
                .map(|n| self.tokens.part[..n].join("/"))
                .collect(),
        };
        let tab = innertabs::of(TAB);
        let shown = layout::inner_tab(tab, Some(self.inner)).map_or(&[][..], |i| i.sections);
        let page = costs::page_of(&b, &opts, shown);
        let open = |key: &str| match key {
            "sections" => self.sections_open,
            "spend-periods" => self.history_open,
            "consumers" => self.consumers.unwrap_or(true),
            "tokens" => self.tokens.is_open(b.tokens.as_ref()),
            "langfuse" => self.langfuse.unwrap_or(true),
            _ => true,
        };
        let draw = pagedraw::Draw {
            p,
            w,
            open: &open,
            typing: self.typing.as_deref(),
            fold: layout::FOLD_ROWS,
            cursor: (b.day.table.is_none() && self.sess_at > 0)
                .then(|| ("costs-grp", self.sess_at - 1)),
            keyed: None,
            at: Default::default(),
        };
        let mut out = vec![innertabs::strip(tab, self.inner, &b.amber, p, w)];
        let mut at: Vec<(&'static str, usize)> = vec![];
        // A section with nothing to show still has its anchor, so a link to it lands there.
        for id in shown {
            at.push((*id, out.len()));
            if let Some(sec) = page.iter().find(|s| s.id == *id) {
                draw.section(sec, &mut out);
            }
        }
        (out, at)
    }
}

#[cfg(test)]
mod tests;
