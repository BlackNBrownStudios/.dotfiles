//! Draws a page described once in `hub_core::view` (sections of lines, tiles, switches, tables,
//! charts and folds) as terminal lines: the drawer agent-web's `static/page.js` is on the web.
//! A page's words and figures come from its description; this file only lays them out.

use hub_core::boards::HourGrid;
use hub_core::view::{
    Bar, Chart, Head, Kind, Lanes, Mark, Part, Run, Section, Table, Tile, Tone, Unit,
};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::fit::{self, cell, clip_line, Cell};
use crate::fmt::{bar, Palette};
use crate::machinetab::BLOCKS;

/// The width of a field's label column, as the longest label.
// mechanism: a display width the field labels line up on, not an operator choice.
const LABEL: usize = 14;

/// The hour grid's project column: its floor, and the width it never passes.
// mechanism: a display width, the names cut before the hours, not an operator choice.
const GRID_NAME: (usize, usize) = (8, 24);

/// The terminal width a column's cap is set for; a wider one grows a growing cap by half of each
/// column it adds.
// mechanism: the narrowest terminal the hub is laid out for.
const BASE_W: usize = 80;

/// A swimlane label column's least and most width.
// mechanism: a display width, a third of the line kept readable, not an operator choice.
const LANE_LABEL: (usize, usize) = (16, 40);

/// Cells of a meter, brackets apart.
// mechanism: a display width, the meter column of a page table, not an operator choice.
const METER_CELLS: usize = 10;

/// A page with a tab's own table, drawn for the terminal: the lines over the list (the head, what
/// leads the table, the view's chips) and the list (its header, then a line per row), which the
/// tab windows under its cursor.
pub struct Drawn {
    pub top: Vec<Line<'static>>,
    pub list: Vec<Line<'static>>,
}

/// How a page draws here: the palette and width, which keyed folds are open, the query being
/// typed into the tab's own table (pre ""), the rows a table draws before its `+N more` line
/// (`fold`), the row a cursor sits on (a table id and the index among its rows that click, or
/// among all its rows when its table has none that clicks), and the table that holds the
/// table keys on a page of several. The cursor's table draws every row, since the cursor reaches
/// each, and `at` says which output line the cursor's row is on once drawn.
pub struct Draw<'a> {
    pub p: Palette,
    pub w: usize,
    pub open: &'a dyn Fn(&str) -> bool,
    pub typing: Option<&'a str>,
    pub fold: usize,
    pub cursor: Option<(&'a str, usize)>,
    pub keyed: Option<Keyed<'a>>,
    pub at: std::cell::Cell<Option<usize>>,
}

/// The table with the table keys (by its id): the query typed into it and what its keys are.
#[derive(Clone, Copy)]
pub struct Keyed<'a> {
    pub id: &'a str,
    pub typing: Option<&'a str>,
    pub keys: &'a str,
}

impl Draw<'static> {
    /// A page drawn whole: every fold open, no query, cursor or keyed table, `FOLD_ROWS` a table.
    pub fn plain(p: Palette, w: usize) -> Self {
        Draw {
            p,
            w,
            open: &|_| true,
            typing: None,
            fold: hub_core::layout::FOLD_ROWS,
            cursor: None,
            keyed: None,
            at: Default::default(),
        }
    }
}

impl Draw<'_> {
    fn style(&self, t: Tone) -> Style {
        match t {
            Tone::Plain => Style::new(),
            Tone::Dim => self.p.dim(),
            Tone::Head => self.p.head(),
            Tone::Ok => self.p.good(),
            Tone::Warn => self.p.warn(),
            Tone::Bad => self.p.bad(),
        }
    }

    fn line(&self, spans: Vec<Span<'static>>) -> Line<'static> {
        clip_line(Line::from(spans), self.w)
    }

    /// Runs a space apart.
    fn runs(&self, runs: &[Run]) -> Vec<Span<'static>> {
        let mut out = vec![];
        for (i, r) in runs.iter().enumerate() {
            if i > 0 {
                out.push(Span::raw(" "));
            }
            out.push(Span::styled(r.text.full().to_string(), self.style(r.tone)));
        }
        out
    }

    /// A tile's words: its label, its figure in its verdict's hue, and what is under it.
    fn tile(&self, t: &Tile) -> Vec<Span<'static>> {
        let hue = match t.tone {
            Tone::Plain => self.p.head(),
            tone => self.style(tone),
        };
        let mut out = vec![
            Span::styled(format!("{} ", t.label.full()), self.p.dim()),
            Span::styled(t.value.full().to_string(), hue),
        ];
        if !t.sub.is_empty() {
            out.push(Span::raw(" "));
            out.extend(self.runs(&t.sub));
        }
        out
    }

    /// A keyed fold opens by its reader's key; one with no key draws open.
    fn is_open(&self, f: Option<&hub_core::view::Fold>) -> bool {
        f.is_none_or(|f| f.hotkey.is_none() || (self.open)(f.key))
    }

    /// A fold's mark, and the key that flips it with what it does now.
    fn fold_keys(&self, f: Option<&hub_core::view::Fold>) -> (&'static str, String) {
        match f.and_then(|f| f.hotkey) {
            Some(k) if self.is_open(f) => ("- ", format!("  {k} folds it")),
            Some(k) => ("+ ", format!("  {k} opens it")),
            None => ("", String::new()),
        }
    }

    /// A head on one line; one wider than the pane wraps its verdict between clauses, each
    /// further line under the first's words.
    fn head(&self, h: &Head) -> Vec<Line<'static>> {
        let (mark, keys) = self.fold_keys(h.fold.as_ref());
        let mut name = format!("{mark}{}", h.name.full().to_uppercase());
        if let Some(n) = &h.count {
            name += &format!(" ({n})");
        }
        let tone = if h.tone == Tone::Plain {
            Tone::Dim
        } else {
            h.tone
        };
        let says = h.says.as_ref().map_or("", |s| s.full());
        let lead = fit::len(&name) + 2;
        let wide = lead + fit::len(says) + fit::len(&keys);
        // A verdict of " | " parts breaks between them, else between its clauses.
        let sep = if says.contains(" | ") { " | " } else { ", " };
        let parts: Vec<&str> = says.split(sep).collect();
        let mut said = if self.w > 0 && wide > self.w && self.w > lead + 10 {
            fit::wrap(&parts, sep, self.w - lead - 1)
        } else {
            vec![says.to_string()]
        };
        if said.len() > 1 {
            // A wrapped line keeps its separator at its end.
            let n = said.len();
            for l in &mut said[..n - 1] {
                l.push_str(sep.trim_end());
            }
        }
        let mut out = vec![];
        for (i, text) in said.into_iter().enumerate() {
            let mut s = if i == 0 {
                vec![Span::styled(name.clone(), self.p.head())]
            } else {
                vec![Span::raw(" ".repeat(lead - 2))]
            };
            if !text.is_empty() {
                s.push(Span::styled(format!("  {text}"), self.style(tone)));
            }
            out.push(s);
        }
        if let Some(last) = out.last_mut() {
            last.push(Span::styled(keys, self.p.dim()));
        }
        out.into_iter().map(|s| self.line(s)).collect()
    }

    /// One section: its head, and its parts unless its fold is shut.
    pub fn section(&self, s: &Section, out: &mut Vec<Line<'static>>) {
        if let Some(h) = &s.head {
            out.extend(self.head(h));
            if !self.is_open(h.fold.as_ref()) {
                return;
            }
        }
        self.parts(&s.parts, out);
        out.push(Line::raw(""));
    }

    /// Sections drawn as one block, with no blank line after the last.
    pub fn block(&self, sections: &[Section]) -> Vec<Line<'static>> {
        let mut out = vec![];
        for s in sections {
            self.section(s, &mut out);
        }
        if out.last().is_some_and(|l| l.width() == 0) {
            out.pop();
        }
        out
    }

    /// A whole page, each section's id at the line it starts on (the `n`/`N` anchors).
    pub fn page(&self, page: &[Section]) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let (mut out, mut at) = (vec![], vec![]);
        for s in page {
            at.push((s.id, out.len()));
            self.section(s, &mut out);
        }
        (out, at)
    }

    fn parts(&self, parts: &[Part], out: &mut Vec<Line<'static>>) {
        for part in parts {
            self.part(part, out);
        }
    }

    /// Parts that belong to no section: the lines under a head some other page draws.
    pub fn parts_lines(&self, parts: &[Part]) -> Vec<Line<'static>> {
        let mut out = vec![];
        self.parts(parts, &mut out);
        out
    }

    fn part(&self, part: &Part, out: &mut Vec<Line<'static>>) {
        match part {
            Part::Line { runs } => out.push(self.line(self.runs(runs))),
            Part::Keys { keys } => out.push(self.line(vec![Span::styled(*keys, self.p.dim())])),
            Part::Field { label, runs } => out.extend(self.field(label, runs)),
            // A control the web wires; the terminal reaches it by the keys its Keys part names.
            Part::Ctl(_) | Part::Form(_) => {}
            Part::Legend { marks } => out.push(self.legend(marks)),
            Part::Lanes(l) => self.lanes(l, out),
            Part::Tiles { tiles } => {
                // Tiles fill a line, and one that would pass the pane starts the next.
                let mut s: Vec<Span<'static>> = vec![];
                for t in tiles {
                    let tile = self.tile(t);
                    let width = |v: &[Span]| v.iter().map(|x| fit::len(&x.content)).sum::<usize>();
                    if !s.is_empty() && self.w > 0 && width(&s) + 3 + width(&tile) > self.w {
                        out.push(self.line(std::mem::take(&mut s)));
                    } else if !s.is_empty() {
                        s.push(Span::raw("   "));
                    }
                    s.extend(tile);
                }
                out.push(self.line(s));
            }
            Part::Switch(sw) => {
                let mut s = vec![Span::styled(format!("{}: ", sw.label), self.p.dim())];
                for o in &sw.opts {
                    s.push(if o.on {
                        Span::styled(format!("[{}]", o.name.full()), self.p.head())
                    } else {
                        Span::raw(format!(" {} ", o.name.full()))
                    });
                }
                s.push(Span::styled(format!("  {}", sw.hotkey), self.p.dim()));
                out.push(self.line(s));
            }
            Part::Table(t) => self.table(t, out),
            Part::Chart(c) => self.chart(c, out),
            // Kept as written: each line on its own, wrapped to the pane, never clipped.
            Part::Pre { text } => self.pre(text, out),
            Part::Fold { fold, name, parts } => {
                let (mark, keys) = self.fold_keys(Some(fold));
                out.push(self.line(vec![
                    Span::styled(format!("{mark}{}", name.full()), self.p.head()),
                    Span::styled(keys, self.p.dim()),
                ]));
                if self.is_open(Some(fold)) {
                    self.parts(parts, out);
                }
            }
        }
    }

    /// The state chips (the one in force in the head style) and the typed or standing query of
    /// the tab's own table, on a line over it.
    fn pre(&self, text: &str, out: &mut Vec<Line<'static>>) {
        for l in text.lines() {
            out.extend(crate::projtab::wrapped(
                "  ",
                l,
                Style::default(),
                self.p,
                self.w,
            ));
        }
    }

    fn query(&self, t: &Table) -> Option<Line<'static>> {
        if !t.pre.is_empty() {
            return None;
        }
        let v = t.view.as_ref()?;
        let s = self.chips(v, self.typing);
        (!s.is_empty()).then(|| self.line(s))
    }

    /// A view's state chips (when it has more than one and any row to split) then its typed or
    /// standing query.
    fn chips(&self, v: &hub_core::table::Summary, typing: Option<&str>) -> Vec<Span<'static>> {
        let mut s: Vec<Span<'static>> = vec![];
        if v.states.len() > 1 && v.total > 0 {
            for (i, c) in v.states.iter().enumerate() {
                let hue = c
                    .tone
                    .map_or_else(Style::new, |l| self.style(Tone::level(l)));
                let lit = if i == 0 {
                    v.state.is_empty()
                } else {
                    v.state == c.state
                };
                s.push(Span::styled(
                    format!("{}{} {}", if i == 0 { "" } else { "  " }, c.state, c.n),
                    if lit { hue.patch(self.p.head()) } else { hue },
                ));
            }
        }
        let bar = if s.is_empty() { "" } else { " | " };
        match typing {
            Some(typed) => s.push(Span::styled(format!("{bar}/{typed}_"), self.p.head())),
            None if !v.q.is_empty() => s.push(Span::raw(format!("{bar}/{}", v.q))),
            None => {}
        }
        s
    }

    /// A headed table's head, then one line of its chips, query, sort and (on the keyed table)
    /// keys, then its legend.
    fn table_head(&self, t: &Table, h: &Head, out: &mut Vec<Line<'static>>) {
        out.extend(self.head(h));
        let Some(v) = &t.view else {
            return;
        };
        let keyed = self.keyed.filter(|k| k.id == t.id);
        let typing = keyed.and_then(|k| k.typing);
        let queried = typing.is_some() || !v.q.is_empty();
        let mut s = self.chips(v, typing);
        if !v.sort.is_empty() {
            let mark = crate::datatable::dir_mark(v.dir);
            s.push(Span::raw(format!(" | sort {}{mark}", v.sort)));
        }
        if let Some(k) = keyed {
            s.push(Span::styled(format!("   {}", k.keys), self.p.dim()));
        }
        out.extend(self.split_chips(s, v, queried));
        if let Some(l) = &v.legend {
            let words: Vec<&str> = l.full().split(' ').collect();
            out.extend(
                fit::wrap(&words, " ", self.w)
                    .into_iter()
                    .map(|l| Line::styled(l, self.p.dim())),
            );
        }
    }

    /// A head's chips line, or, when it holds a query and is wider than the page, the state chips
    /// on one line and the query, sort and keys on the next, so a typed query never clips off the
    /// end. With no query the one line stays, clipped at the page's width.
    fn split_chips(
        &self,
        mut s: Vec<Span<'static>>,
        v: &hub_core::table::Summary,
        queried: bool,
    ) -> Vec<Line<'static>> {
        let states = if v.states.len() > 1 && v.total > 0 {
            v.states.len()
        } else {
            0
        };
        let wide = s.iter().map(|x| x.width()).sum::<usize>() > self.w;
        if !queried || !wide || states == 0 || states >= s.len() {
            return (!s.is_empty()).then(|| self.line(s)).into_iter().collect();
        }
        let mut rest = s.split_off(states);
        let first = rest[0]
            .content
            .trim_start_matches(" | ")
            .trim_start()
            .to_string();
        rest[0] = Span::styled(first, rest[0].style);
        vec![self.line(s), self.line(rest)]
    }

    /// What a table with no row says: that none matches when a view narrowed a headed one, else
    /// its own empty words, if any.
    fn empty(&self, t: &Table) -> Option<Line<'static>> {
        let narrowed = t.view.as_ref().is_some_and(|v| v.total > 0);
        let says = match &t.empty {
            _ if narrowed && t.head.is_some() => "no row matches (/ query, f state, x clears)",
            Some(e) => e.full(),
            None => return None,
        };
        Some(self.line(vec![Span::styled(says.to_string(), self.p.dim())]))
    }

    fn table(&self, t: &Table, out: &mut Vec<Line<'static>>) {
        match &t.head {
            Some(h) => self.table_head(t, h, out),
            None => out.extend(self.query(t)),
        }
        if t.rows.is_empty() {
            out.extend(self.empty(t));
            return;
        }
        let cursor = self.cursor.filter(|(id, _)| *id == t.id);
        let shown = if cursor.is_some() {
            t.rows.len()
        } else {
            t.rows.len().min(self.fold)
        };
        let (grid, hit) = self.grid(t, shown);
        // The header is the first line the table draws, then one line a row.
        if let Some(i) = hit {
            self.at.set(Some(out.len() + 1 + i));
        }
        out.extend(grid);
        // A described table keeps its own sort, so the rows past the fold are more, not older.
        if t.rows.len() > shown {
            out.push(self.line(vec![Span::styled(
                format!("  +{} more", t.rows.len() - shown),
                self.p.dim(),
            )]));
        }
        if let Some(m) = &t.more {
            out.push(self.line(vec![Span::styled(m.full().to_string(), self.p.dim())]));
        }
    }

    /// A label with its runs' words wrapped beside it. A link beside other words is an action
    /// with no click target here (the tab's own key opens it), so it is left out; a field whose
    /// every run links keeps their words, since they are its value.
    fn field(&self, label: &str, runs: &[hub_core::view::Run]) -> Vec<Line<'static>> {
        let all_linked = runs.iter().all(|r| r.href.is_some());
        let text: Vec<&str> = runs
            .iter()
            .filter(|r| all_linked || r.href.is_none())
            .map(|r| r.text.full())
            .collect();
        let width = self.w.saturating_sub(LABEL + 3).max(20);
        fit::labelled(label, &text.join(" "), LABEL, width, self.p.dim())
    }

    /// A section's head and the parts before the tab's own table (pre "", with a search), drawn
    /// as `section` does; it returns that table for the tab to window under its cursor and its own
    /// chips (`own_grid`), and the parts after it are `under`'s. With no own table every part is
    /// drawn here.
    pub fn around<'s>(&self, s: &'s Section, out: &mut Vec<Line<'static>>) -> Option<&'s Table> {
        if let Some(h) = &s.head {
            out.extend(self.head(h));
        }
        for part in &s.parts {
            match part {
                Part::Table(t) if is_own(t) => return Some(&**t),
                p => self.part(p, out),
            }
        }
        None
    }

    /// The parts after the tab's own table, drawn as `section` does: what `around` leaves.
    pub fn under(&self, s: &Section) -> Vec<Line<'static>> {
        let after = s
            .parts
            .iter()
            .position(|p| matches!(p, Part::Table(t) if is_own(t)))
            .map_or(&[][..], |i| &s.parts[i + 1..]);
        self.parts_lines(after)
    }

    /// The tab's own table, every row: its header line, then one line per row; with no row, the
    /// words it shows instead.
    pub fn own_grid(&self, t: &Table) -> Vec<Line<'static>> {
        if t.rows.is_empty() {
            let e = t.empty.as_ref().map_or("", |e| e.full());
            return vec![self.line(vec![Span::styled(e.to_string(), self.p.dim())])];
        }
        self.grid(t, t.rows.len()).0
    }

    /// The header and the first `shown` rows, the columns fitted to the width: those that drop
    /// first go first, a growing cap takes half of what the width adds past 80, a flex column the
    /// room the others leave; and which row the cursor is on, among the rows drawn.
    fn grid(&self, t: &Table, shown: usize) -> (Vec<Line<'static>>, Option<usize>) {
        let flex = t.cols.iter().position(|c| c.flex > 0);
        let mut keep: Vec<usize> = (0..t.cols.len()).filter(|&i| Some(i) != flex).collect();
        keep.sort_by_key(|&i| t.cols[i].drop);
        let caps = self.caps(t);
        let cursor = self.cursor.filter(|(id, _)| *id == t.id).map(|(_, i)| i);
        let pickable = self.pickable(t);
        let (mut clicks, mut hit) = (0, None);
        let rows = t.rows[..shown]
            .iter()
            .enumerate()
            .map(|(at, r)| {
                let on = pickable(r) && {
                    clicks += 1;
                    cursor == Some(clicks - 1)
                };
                if on {
                    hit = Some(at);
                }
                let mut cells = self.cells(r, on);
                // A growing column holds names, which give up their repo before their job.
                for &(i, n) in caps.iter().filter(|&&(i, _)| t.cols[i].grow > 0) {
                    if let Some(c) = cells.get_mut(i) {
                        c.text = short(&c.text, n);
                    }
                }
                cells
            })
            .collect();
        let mark = t.view.as_ref().and_then(|v| {
            let at = t.cols.iter().position(|c| c.key == v.sort)?;
            Some((at, crate::datatable::dir_mark(v.dir)))
        });
        let mut lines = fit::Table {
            header: t.cols.iter().map(|c| c.name).collect(),
            rows,
            keep,
            flex,
            flexmin: flex.map_or(0, |f| t.cols[f].flex),
            flexkeep: flex.is_some(),
            right: (0..t.cols.len()).filter(|&i| t.cols[i].num).collect(),
            cap: caps,
            mark,
        }
        .fit(self.w, self.p.head());
        // The keyed table's picked row wears the pick on its whole line, which Infra finds to
        // scroll it into view (`datatable::ROW`).
        let keyed = self.keyed.is_some_and(|k| k.id == t.id);
        if let Some(l) = hit.filter(|_| keyed).and_then(|i| lines.get_mut(i + 1)) {
            *l = std::mem::take(l).style(self.p.sel());
        }
        (lines, hit)
    }

    /// Each column's width cap: a growing cap takes half of what the width adds past 80.
    fn caps(&self, t: &Table) -> Vec<(usize, usize)> {
        let spare = self.w.saturating_sub(BASE_W) / 2;
        (0..t.cols.len())
            .map(|i| match t.cols[i] {
                c if c.grow > 0 => (i, (c.cap + spare).min(c.grow)),
                c => (i, c.cap),
            })
            .filter(|&(_, n)| n > 0)
            .collect()
    }

    /// Which rows a cursor steps through: those that click, or every row of a table none of whose
    /// rows clicks (Enter opens the row's record there, or the tab's own key acts on it).
    fn pickable(&self, t: &Table) -> impl Fn(&hub_core::view::Row) -> bool {
        let every = t.rows.iter().all(|r| r.go.is_none());
        move |r| every || r.go.is_some()
    }

    /// One table row's cells: a meter cell's bar before its text, the first cell indented by depth
    /// with its open mark.
    fn cells(&self, r: &hub_core::view::Row, on: bool) -> Vec<Cell> {
        let row_style = match r.kind {
            _ if on => self.p.sel(),
            Kind::Sel => self.p.sel(),
            Kind::Total => self.p.head(),
            Kind::Plain => Style::new(),
        };
        r.cells
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut text = c.value.clone();
                if let Some(m) = c.meter {
                    let pc = |f: f64| (f.clamp(0.0, 1.0) * 100.0).round() as u32;
                    let (on, off) = bar(Some(pc(m.frac)), m.mark.map(pc), METER_CELLS);
                    text = format!("[{on}{off}] {text}");
                }
                for m in &c.more {
                    text = format!("{text}  {}", m.text.full());
                }
                if i == 0 && (r.depth > 0 || r.opens.is_some()) {
                    let mark = match r.opens {
                        Some(true) => "- ",
                        Some(false) => "+ ",
                        None => "  ",
                    };
                    text = format!("{}{mark}{text}", "  ".repeat(r.depth));
                }
                cell(text, row_style.patch(self.style(c.tone)))
            })
            .collect()
    }

    /// A chart's numbers under its name: a row per project, busiest first, an hour with none as
    /// `.`, and the `merged` total last. The name and then the totals give up their
    /// room before an hour does.
    fn hour_grid(&self, name: &str, g: &HourGrid, out: &mut Vec<Line<'static>>) {
        // A width of 0 is no limit, as in `fit::Table::fit`.
        let w = if self.w == 0 { usize::MAX } else { self.w };
        let hours = 3 * g.hours.len() + 5;
        let name_w = g
            .rows
            .iter()
            .map(|r| fit::len(&r.project))
            .fold("merged".len(), usize::max)
            .min(GRID_NAME.1)
            .min(w.saturating_sub(hours).max(GRID_NAME.0));
        let fits = name_w + hours <= w;
        let row = |name: &str, counts: &[usize]| {
            let cells: String = counts
                .iter()
                .map(|n| match n {
                    0 => "  .".to_string(),
                    n => format!("{n:>3}"),
                })
                .collect();
            let name: String = name.chars().take(name_w).collect();
            let all: usize = counts.iter().sum();
            let all = if fits {
                format!("{all:>5}")
            } else {
                String::new()
            };
            format!("{name:<name_w$}{cells}{all}")
        };
        let head: String = g.hours.iter().map(|h| format!(" {h:02}")).collect();
        let mut push = |t: String, s: Style| out.push(self.line(vec![Span::styled(t, s)]));
        push(name.to_string(), self.p.head());
        let all = if fits { "  all" } else { "" };
        push(format!("{:<name_w$}{head}{all}", "hour"), self.p.dim());
        for r in &g.rows {
            push(row(&r.project, &r.counts), Style::new());
        }
        push(row("merged", &g.total), self.p.head());
    }

    /// Columns of blocks, tallest at full height: the first part of a bar in the normal colour
    /// (a toned bar in its tone), the rest dim, a day with no figure as a gap mark, and the picked
    /// bar highlighted with its words under the axis. Too narrow for every bar, it keeps the newest.
    fn chart(&self, c: &Chart, out: &mut Vec<Line<'static>>) {
        if let Some(g) = &c.numbers {
            return self.hour_grid(c.name.full(), g, out);
        }
        let room = self.w.saturating_sub(9).max(1);
        let bars = &c.bars[c.bars.len().saturating_sub(room)..];
        if bars.iter().all(|b| b.none) {
            return;
        }
        let max = bars.iter().map(bar_total).fold(0.0, f64::max).max(0.01);
        // 160 web pixels are six terminal rows.
        let height = (c.height as usize * 6 / 160).max(1);
        let step = if self.w >= 2 * bars.len() + 9 { 2 } else { 1 };
        out.push(self.line(vec![Span::styled(
            format!("  {}", c.name.full()),
            self.p.head(),
        )]));
        for row in (0..height).rev() {
            out.push(self.chart_row(c, bars, row, height, max, step));
        }
        let first = bars.first().map_or("", |b| b.bar_label.as_str());
        let last = bars.last().map_or("", |b| b.bar_label.as_str());
        let labels = if bars.len() > 1 {
            let gap = (step * bars.len()).saturating_sub(first.len() + last.len() + 1);
            format!("{first}{}{last}", " ".repeat(gap))
        } else {
            first.to_string()
        };
        out.push(self.line(vec![Span::styled(
            format!("{}{labels}", " ".repeat(8)),
            self.p.dim(),
        )]));
        if !c.legend.is_empty() {
            let names: Vec<&str> = c.legend.iter().map(|s| s.name.full()).collect();
            out.push(self.line(vec![Span::styled(
                format!("{}{}", " ".repeat(8), names.join(" | ")),
                self.p.dim(),
            )]));
        }
        if let Some(b) = bars.iter().find(|b| !c.sel.is_empty() && b.key == c.sel) {
            out.push(self.line(vec![Span::raw(format!("  {}", b.tip.full()))]));
        }
    }

    /// Each mark's character in its tone, then what it stands for.
    fn legend(&self, marks: &[Mark]) -> Line<'static> {
        let mut spans = vec![];
        for m in marks {
            spans.push(Span::styled(m.ch.to_string(), self.style(m.tone)));
            spans.push(Span::styled(format!(" {}  ", m.name), self.p.dim()));
        }
        self.line(spans)
    }

    /// Swimlanes under their name and count: a label column a third of the line (16 to 40), each
    /// lane a bar of `lanes::cells` (one character a cell, the first mark among the segments in
    /// it), then the axis's ends; with no lane, why.
    fn lanes(&self, l: &Lanes, out: &mut Vec<Line<'static>>) {
        out.push(Line::default());
        out.push(self.line(vec![Span::styled(
            format!("{} ({})", l.name.full(), l.lanes.len()),
            self.p.head(),
        )]));
        if l.lanes.is_empty() {
            out.push(self.line(vec![Span::styled(
                format!("  {}", l.empty.full()),
                self.p.dim(),
            )]));
            return;
        }
        let lw = (self.w / 3).clamp(LANE_LABEL.0, LANE_LABEL.1);
        let bar = self.w.saturating_sub(lw + 1).max(10);
        let mark = |k: &str| l.marks.iter().find(|m| m.key == k);
        for lane in &l.lanes {
            let label = format!("{} {}", lane.label.full(), lane.sub.full());
            let mut spans = vec![Span::raw(format!("{:lw$} ", fit::clip(&label, lw)))];
            // One span a run of cells of one key.
            let cells = hub_core::lanes::cells(lane, l.t0, l.t1, bar);
            for g in cells.chunk_by(|a, b| a == b) {
                let (ch, st) = match g[0].and_then(mark) {
                    Some(Mark { ch, tone, .. }) => (*ch, self.style(*tone)),
                    None => (' ', self.p.dim()),
                };
                spans.push(Span::styled(ch.to_string().repeat(g.len()), st));
            }
            out.push(self.line(spans));
        }
        let gap = bar.saturating_sub(l.from.len() + l.to.len());
        out.push(self.line(vec![Span::styled(
            format!("{:lw$} {}{:gap$}{}", "", l.from, "", l.to),
            self.p.dim(),
        )]));
    }

    /// One row of a chart's blocks, the axis figure on the top row.
    fn chart_row(
        &self,
        c: &Chart,
        bars: &[Bar],
        row: usize,
        height: usize,
        max: f64,
        step: usize,
    ) -> Line<'static> {
        let figure = match c.unit {
            Unit::Usd => agent_core::fmt::usd_est(max),
            Unit::Ms => format!("{max:.0} ms"),
            Unit::Count => format!("{max:.0}"),
            Unit::Hours => format!("{max:.0} h"),
            Unit::None => String::new(),
        };
        let axis = if row == height - 1 {
            format!("{figure:>7} ")
        } else {
            " ".repeat(8)
        };
        let mut spans = vec![Span::styled(axis, self.p.dim())];
        for b in bars {
            let units = |v: f64| v / max * height as f64;
            let all = bar_total(b);
            let mut fill = ((units(all) - row as f64).clamp(0.0, 1.0) * 8.0).round() as usize;
            // A figure too small to round to a block still shows, never as a gap or $0.
            if row == 0 && fill == 0 && all > 0.0 {
                fill = 1;
            }
            // A toned bar carries a mark of its own, so it reads with no colour too.
            let ch = match b.tone {
                _ if b.none && row == 0 => '.',
                Tone::Warn | Tone::Bad if fill > 0 => 'x',
                Tone::Dim if fill > 0 => '.',
                _ => BLOCKS[fill],
            };
            let first = b.segs.first().map_or(0.0, |s| s.v);
            let style = if b.key == c.sel {
                self.p.sel()
            } else if b.tone != Tone::Plain {
                self.style(b.tone)
            } else if units(first) >= row as f64 + 0.5 {
                Style::new()
            } else {
                self.p.dim()
            };
            spans.push(Span::styled(ch.to_string(), style));
            if step == 2 {
                spans.push(Span::raw(" "));
            }
        }
        self.line(spans)
    }
}

/// The tab's own table: no prefix, and a search box.
fn is_own(t: &Table) -> bool {
    t.pre.is_empty() && !t.hint.is_empty()
}

/// `text` in `w` columns. A name with a `/` part gives up the part before it first: every workflow
/// of one repo clipped from the end would read the same.
fn short(text: &str, w: usize) -> String {
    match text.split_once(" / ") {
        Some((repo, job)) if fit::len(text) > w && fit::len(job) + 5 < w => {
            let keep: String = repo.chars().take(w - fit::len(job) - 4).collect();
            format!("{keep}~ / {job}")
        }
        _ => text.to_string(),
    }
}

/// A bar's height in its unit, its parts summed.
fn bar_total(b: &hub_core::view::Bar) -> f64 {
    b.segs.iter().map(|s| s.v).sum()
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn a_short_name_gives_up_the_part_before_its_slash() {
        assert_eq!(short("app / Tests", 24), "app / Tests");
        assert_eq!(
            short("unity-core-playground / Multi", 24),
            "unity-core-play~ / Multi"
        );
        assert_eq!(short("repo / a workflow far too long for it", 24).len(), 37);
        assert_eq!(short("ns/job-with-a-long-enough-name", 24).len(), 30);
    }

    #[test]
    fn a_field_keeps_linked_words_that_are_its_value_and_drops_an_action_link() {
        use super::{Draw, Palette};
        use hub_core::view::{Part, Run, Tone};
        let said = |runs: Vec<Run>| -> String {
            let d = Draw::plain(Palette { no_color: true }, 80);
            let lines = d.parts_lines(&[Part::Field { label: "Run", runs }]);
            lines.iter().map(|l| l.to_string()).collect()
        };
        let action = said(vec![
            Run::new("12:00 ok", Tone::Plain),
            Run::link("Open run", "https://x".into()),
        ]);
        assert!(
            action.contains("12:00 ok") && !action.contains("Open run"),
            "{action}"
        );
        let value = said(vec![Run::link("alpha-spend", "/alerts".into())]);
        assert!(value.contains("alpha-spend"), "{value}");
    }
}
