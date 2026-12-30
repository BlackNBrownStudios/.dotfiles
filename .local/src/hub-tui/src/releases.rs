//! The Releases page: every app from `hub_core::releases::read` on the shared data table
//! (`datatable`: `/` query, `f` state, `s`/`S` sort, `x` clear), one row each with what is live
//! where it matters most. The opened app's pane lists its headline env's channels, its other envs
//! under a fold (`F`), then its changelog. The page is the layout's inner tabs (Apps and Release
//! runs, `hub_core::layout`), switched with Left/Right.

use std::collections::HashMap;

use agent_core::fmt::dur_secs;
use hub_core::app_status::AppStatus;
use hub_core::builds::Builds;
use hub_core::lanes::Flow;
use hub_core::layout;
use hub_core::releases::{page, App, Changelog, Level, Releases};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::clip_line;
use crate::fmt::{clock, Palette};
use crate::innertabs;
use crate::pagedraw::Draw;
use crate::projtab::wrapped;

/// A line's colour where only trouble is coloured: a green line would shout.
pub(crate) fn alert(l: Level, p: Palette) -> Style {
    if l == Level::Ok {
        Style::default()
    } else {
        level(l, p)
    }
}

/// The width of the pane's labels, as the longest one.
const LABEL: usize = 9;
/// A read for the opened app's pane (its changelog, its status): whose it is, whether a worker
/// is still on it (one at a time, so holding a key over many apps asks for the last one only),
/// what came back, None while it is being read, and when it came back.
#[derive(Debug)]
pub struct PaneRead<T> {
    pub project: String,
    pub busy: bool,
    pub read: Option<Result<T, String>>,
    pub at: Option<std::time::Instant>,
}

impl<T> Default for PaneRead<T> {
    fn default() -> Self {
        PaneRead {
            project: String::new(),
            busy: false,
            read: None,
            at: None,
        }
    }
}

impl<T> PaneRead<T> {
    /// Nothing read yet, or the last read is `every` old.
    pub fn due(&self, every: std::time::Duration) -> bool {
        self.read.is_none() || self.at.is_some_and(|t| t.elapsed() >= every)
    }

    /// Take the answer to the read of `want`. A late answer for a pane since reopened on
    /// another target leaves it alone: that target's own read is the one in flight.
    pub fn answer(&mut self, want: &str, r: Result<T, String>) {
        if want == self.project {
            self.busy = false;
            self.read = Some(r);
            self.at = Some(std::time::Instant::now());
        }
    }
}

impl PaneRead<Changelog> {
    /// The tag `by` places away from the one on show: positive is older.
    pub fn neighbour(&self, by: isize) -> Option<String> {
        let c = self.read.as_ref()?.as_ref().ok()?;
        c.neighbour(by).map(String::from)
    }
}

#[derive(Default)]
pub struct ReleasesView {
    /// The query, state chip and sort, applied by `hub_core::table::View` as agent-web does.
    pub table: DataTable,
    /// Whether the pane is open, and how far it is scrolled.
    pub open: bool,
    pub down: usize,
    /// The opened app's other envs are unfolded (`F`).
    pub others: bool,
    pub cl: PaneRead<Changelog>,
    /// The opened app's checks (`hub_core::app_status`), as the web's `#releases/apps/<app>`.
    pub st: PaneRead<AppStatus>,
    /// A release's page (`hub_core::release_page`, the web's `#releases/apps/<app>/<version>`)
    /// drawn atop the app's pane: `project` is the `<app>/<version>` a link named, empty for none.
    pub rel: PaneRead<hub_core::release_page::Page>,
    /// A version's page (`hub_core::version_page`, the web's `#releases/versions/<project>/<version>`)
    /// drawn atop the pane of any app the project owns: `project` is the `<project>/<version>` a
    /// link named, empty for none.
    pub ver: PaneRead<hub_core::version_page::Page>,
    /// The inner tab picked (a `layout::Inner` id of Releases); empty until one is.
    pub inner: &'static str,
    /// The app a page link named (`releases apps/<name>`), selected once the snapshot is read.
    pub want: Option<RowId>,
    /// Flow's project and window (`hub_core::lanes`); empty is the default of each.
    pub flow_project: String,
    pub flow_window: String,
    /// How far Flow is scrolled.
    pub flow_down: usize,
}

/// The Releases sections that need a look, for the counts on their inner tabs: a bad app.
pub fn flagged(s: &Releases) -> Vec<&'static str> {
    let mut out = vec![];
    if s.needs_look() {
        out.push("table");
    }
    out
}

/// The row a selection stands for, so a new snapshot keeps the same app selected.
pub type RowId = String;

pub fn row_id(a: &App) -> RowId {
    a.project.clone()
}

pub(crate) fn level(l: Level, p: Palette) -> Style {
    match l {
        Level::Bad => p.bad(),
        Level::Warn => p.warn(),
        Level::Ok => p.good(),
        Level::Neutral => p.dim(),
    }
}

/// A page read drawn atop the opened app's pane, for the `<id>/<version>` it was read for.
pub enum PageRead {
    Release(String, Box<Result<hub_core::release_page::Page, String>>),
    Version(String, Box<Result<hub_core::version_page::Page, String>>),
}

impl ReleasesView {
    /// Take a page read into the pane it was read for (`PaneRead::answer`).
    pub fn answer(&mut self, r: PageRead) {
        match r {
            PageRead::Release(want, r) => self.rel.answer(&want, *r),
            PageRead::Version(want, r) => self.ver.answer(&want, *r),
        }
    }

    /// The tab on a fresh view of `q`, nothing selected or open.
    pub fn open_view(&mut self, q: String) {
        self.table.view = hub_core::table::View {
            q,
            ..Default::default()
        };
        self.table.sel = 0;
        self.open = false;
        self.down = 0;
        self.inner = "";
    }

    /// The inner tab shown: the one picked, or the first.
    pub fn on(&self) -> &'static str {
        layout::inner_tab(innertabs::of("releases"), Some(self.inner)).map_or("", |i| i.id)
    }

    /// Show inner tab `id`. The app pane is the Apps tab's: it closes when another is shown.
    pub fn show(&mut self, id: &'static str) {
        self.inner = id;
        if self.on() != "apps" {
            self.open = false;
        }
    }

    /// Flow over the reads the tab holds: `b` the builds read, `s` the releases snapshot.
    pub fn flow(&self, b: &Builds, s: &Releases, now: i64) -> Flow {
        hub_core::lanes::build(b, s, &self.flow_project, &self.flow_window, now)
    }

    /// `flow [project] [24h|7d|30d|from..to]` (`hub tab 'releases flow trader 24h'`, `... trader
    /// 2026-11-10..2026-11-15`): Flow, on the project and window it names; a word that is a
    /// window (a name or a day pair) is the window, any other the project.
    pub fn flow_ask(&mut self, words: &str) {
        self.show("flow");
        self.flow_down = 0;
        for w in words.split_whitespace() {
            if hub_core::lanes::is_window(w) {
                self.flow_window = w.to_string();
            } else {
                self.flow_project = w.to_string();
            }
        }
    }

    /// Flow's project `by` places along `f`'s picker, wrapping (`]` next, `[` back).
    pub fn flow_step(&mut self, f: &Flow, by: isize) {
        let n = f.projects.len() as isize;
        if n == 0 {
            return;
        }
        let at = f.projects.iter().position(|p| *p == f.project);
        let to = at.map_or(0, |i| (i as isize + by).rem_euclid(n));
        self.flow_project = f.projects[to as usize].clone();
        self.flow_down = 0;
    }

    /// Flow's next named window (`w`), wrapping; from a day pair, the first.
    pub fn flow_next_window(&mut self) {
        let ws = &hub_core::lanes::WINDOWS;
        // The name drawn (an empty or unknown one is the default's), or the first from a pair.
        let on = self.flow_window.trim();
        let next = if hub_core::lanes::is_window(on) && !ws.iter().any(|w| w.0 == on) {
            0
        } else {
            let on = hub_core::lanes::window(on).0;
            ws.iter()
                .position(|w| w.0 == on)
                .map_or(0, |at| (at + 1) % ws.len())
        };
        self.flow_window = ws[next].0.to_string();
    }

    /// The tag `by` places along the picker from the one on show (positive is older), if any.
    pub fn pick(&self, by: isize) -> Option<String> {
        self.cl.neighbour(by)
    }

    /// The apps drawn, in the view's sort or the reader's exceptions-first order.
    pub fn shown<'a>(&self, s: &'a Releases) -> Vec<&'a App> {
        self.table.view.apply(&s.apps)
    }

    /// An app's page (`links::Kind::App`): the whole table on the Apps inner tab, that app
    /// selected now or once the snapshot is read, its pane open from the newest release.
    pub fn open_app(&mut self, s: Option<&Releases>, id: &str) {
        self.open_view(String::new());
        self.inner = "apps";
        self.open = true;
        self.others = true;
        self.cl.project.clear();
        self.st.project.clear();
        self.st.at = None;
        self.rel = PaneRead::default();
        self.ver = PaneRead::default();
        let app = match hub_core::release_page::split(id) {
            Some((app, _)) => {
                self.rel.project = id.to_string();
                app
            }
            None => id,
        };
        self.want = Some(app.to_string());
        if let Some(s) = s {
            self.reselect(s, None);
        }
    }

    /// A version's page (`links::Kind::Version`, `<project>/<version>`): the pane of the project's
    /// own app, else of the first app it owns, with the version's page atop it.
    pub fn open_version(&mut self, s: Option<&Releases>, id: &str) {
        let project = hub_core::release_page::split(id).map_or(id, |(p, _)| p);
        let app = s
            .and_then(|s| {
                hub_core::version_page::owned(s, project)
                    .first()
                    .map(|a| a.project.clone())
            })
            .unwrap_or_else(|| project.to_string());
        self.open_app(s, &app);
        self.ver.project = id.to_string();
    }

    /// The Apps page (`hub_core::releases::page`) drawn by `pagedraw`: the lines over the table
    /// with the view's chips, the table's grid (header first, the selected row marked when `sel`),
    /// and the lines under it. `b` is the builds read, None until it lands.
    pub fn apps(
        &self,
        s: &Releases,
        b: Option<&Builds>,
        p: Palette,
        (w, now, sel): (usize, i64, bool),
    ) -> [Vec<Line<'static>>; 3] {
        let runs = b.map(Builds::release_line);
        let o = page::Opts {
            apps: self.table.view.clone(),
            runs: runs.as_ref(),
            now,
        };
        let d = Draw::plain(p, w);
        let (mut top, mut grid, mut under) = (vec![], vec![], vec![]);
        for sec in page::page(s, &o) {
            if let Some(t) = d.around(&sec, &mut top) {
                grid = d.own_grid(t);
                if t.rows.is_empty() && !s.apps.is_empty() {
                    // A view that hides every row says which keys bring them back.
                    if let Some(l) = grid.first_mut() {
                        l.spans
                            .push(Span::styled("  (/ query, f state, x clears)", p.dim()));
                    }
                } else if sel {
                    self.table.style(&mut grid, p);
                }
            }
            under.extend(d.under(&sec));
        }
        // pagedraw draws a run's text, not its link: the runs count says the hub command it opens.
        if let (Some(c), Some(l)) = (&runs, under.last_mut()) {
            if let Some((t, a)) = c.link.tab_args() {
                l.spans.push(Span::styled(
                    format!("  (hub --tab {t} --q '{a}')"),
                    p.dim(),
                ));
            }
        }
        if !s.apps.is_empty() {
            let chips = clip_line(Line::from(self.table.status(&s.apps, p)), w);
            top.push(chips);
        }
        [top, grid, under]
    }

    /// Move the selection to the row with this id (or the app a page link named) after a read,
    /// or keep the index in range.
    pub fn reselect(&mut self, s: &Releases, id: Option<RowId>) {
        let id = self.want.take().or(id);
        let rows = self.shown(s);
        self.table.reselect(&rows, id, |a, id| a.project == *id);
    }
}
/// A release's page atop the app's pane, as `page::release` describes it, or why not.
pub fn release(
    want: &str,
    read: Option<&Result<hub_core::release_page::Page, String>>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    described("release", want, read, page::release, p, w)
}

/// A version's page atop the pane, as `page::version` describes it, or why not.
pub fn version(
    want: &str,
    read: Option<&Result<hub_core::version_page::Page, String>>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    described("version", want, read, page::version, p, w)
}

fn described<T>(
    word: &str,
    want: &str,
    read: Option<&Result<T, String>>,
    sections: fn(&T, &HashMap<String, String>) -> Vec<hub_core::view::Section>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let (said, style) = match read {
        None => ("reading...".to_string(), p.dim()),
        Some(Err(e)) => (e.clone(), p.warn()),
        Some(Ok(page)) => {
            let (d, mut out) = (Draw::plain(p, w), vec![]);
            for s in sections(page, &HashMap::new()) {
                d.section(&s, &mut out);
            }
            return out;
        }
    };
    vec![
        Line::styled(format!("> {word} {want}: {said}"), style),
        Line::default(),
    ]
}

/// The pane: the app's word and its channels, the headline env's channels, the other envs under
/// a fold (`others` unfolds them), then the app's changelog (`cl`, None while it is being read),
/// then where its flags are.
pub fn detail(
    a: &App,
    others: bool,
    p: Palette,
    now: i64,
    w: usize,
    cl: Option<&Result<Changelog, String>>,
    st: Option<&Result<AppStatus, String>>,
) -> Vec<Line<'static>> {
    let open = |_: &str| others;
    let d = Draw {
        open: &open,
        ..Draw::plain(p, w)
    };
    let mut out = vec![];
    for s in page::app(a, &HashMap::new(), now) {
        d.section(&s, &mut out);
        if s.id == "app" {
            out.extend(status(st, p, now, w));
        }
    }
    out.extend(changelog_lines(cl, p, w));
    d.section(&page::flags_elsewhere(Some(&a.project)), &mut out);
    out
}

/// One tag's changelog and where it sits in the picker, as an app's pane and a project's Changelog
/// tab both draw it: None while it is being read.
pub(crate) fn changelog_lines(
    cl: Option<&Result<Changelog, String>>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let plain = Style::default();
    let mut out = vec![];
    let mut part = |label: &str, text: &str, style: Style| {
        out.extend(wrapped(&format!("  {label:<LABEL$} "), text, style, p, w));
    };
    match cl {
        None => part("Changelog", "reading...", p.dim()),
        Some(Err(e)) => part("Changelog", e, p.warn()),
        Some(Ok(c)) => {
            let place = c.position().map_or(String::new(), |i| {
                format!(", {} of {}", i + 1, c.tags.len())
            });
            part(
                "Changelog",
                &format!(
                    "{} ({}, from {}{place}); [ older, ] newer",
                    c.tag, c.tag_range, c.source
                ),
                plain,
            );
            if c.changelog_md.is_empty() {
                out.extend(wrapped(
                    "    ",
                    &format!("no merged PRs in {}", c.tag_range),
                    p.dim(),
                    p,
                    w,
                ));
            }
            for line in c.changelog_md.lines() {
                if line.trim().is_empty() {
                    out.push(Line::raw(""));
                } else {
                    out.extend(wrapped("    ", line.trim_end(), plain, p, w));
                }
            }
        }
    }
    out
}

/// How many incidents the pane lists; the web lists `app_status::INCIDENTS_SHOWN`.
const INCIDENT_LINES: usize = 5;

/// The app's checks, as its web page says them: the banner, each check's uptime and latency over
/// its last days (one mark a day: `|` all passed, `x` a failed result, `.` no result), then its
/// recent incidents.
fn status(
    st: Option<&Result<AppStatus, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![];
    let head = |text: String, style: Style| {
        clip_line(
            Line::from(vec![
                Span::styled(format!("  {:<LABEL$} ", "Checks"), p.dim()),
                Span::styled(text, style),
            ]),
            w,
        )
    };
    let s = match st {
        None => return vec![head("reading...".into(), p.dim())],
        Some(Err(e)) => {
            return vec![head(
                format!("{}: {e}", hub_core::reading::NOT_READ),
                p.warn(),
            )]
        }
        Some(Ok(s)) => s,
    };
    let checked = s.newest.map_or("no result yet".into(), |t| {
        format!(
            "checked {} ({} ago)",
            clock(t, now),
            dur_secs((now - t) as f64)
        )
    });
    out.push(head(format!("{}, {checked}", s.banner), level(s.level, p)));
    for part in &s.context {
        let style = if part.warn { p.warn() } else { p.dim() };
        out.push(clip_line(
            Line::styled(format!("    {}  {}", part.label, part.text.full()), style),
            w,
        ));
    }
    for e in &s.errors {
        out.push(clip_line(Line::styled(format!("    {e}"), p.warn()), w));
    }
    for c in &s.checks {
        out.extend(check_lines(c, p, w));
    }
    out.extend(incident_lines(s, p, w));
    out
}

/// One check: its name, state, uptimes and latency, then a mark a day.
fn check_lines(c: &hub_core::app_status::Check, p: Palette, w: usize) -> [Line<'static>; 2] {
    let ups: Vec<String> = c.uptime.iter().map(|(k, v)| format!("{k} {v}")).collect();
    let row = clip_line(
        Line::from(vec![
            Span::styled(format!("    {}  ", c.check_name), Style::default()),
            Span::styled(c.state.clone(), level(c.level, p)),
            Span::styled(format!("  {}  {}", ups.join("  "), c.latency_text), p.dim()),
        ]),
        w,
    );
    let room = w.saturating_sub(6).min(c.days.len());
    let marks: Vec<Span> = c.days[c.days.len() - room..]
        .iter()
        .map(|d| match (d.ok, d.fail) {
            (_, f) if f > 0 => Span::styled("x", p.warn()),
            (0, _) => Span::styled(".", p.dim()),
            _ => Span::styled("|", level(Level::Ok, p)),
        })
        .collect();
    [row, Line::from([vec![Span::raw("    ")], marks].concat())]
}

/// The apps with no Gatus check yet, then the recent incidents (an open one amber).
fn incident_lines(s: &AppStatus, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    if !s.unchecked.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!("    no Gatus check yet: {}", s.unchecked.join(", ")),
                p.dim(),
            ),
            w,
        ));
    }
    if s.incidents.is_empty() {
        out.push(Line::styled("    no incidents in 7 days", p.dim()));
    }
    for i in s.incidents.iter().take(INCIDENT_LINES) {
        let style = if i.to.is_none() { p.warn() } else { p.dim() };
        out.push(clip_line(
            Line::styled(format!("    {}  {}", i.check_name, i.text.full()), style),
            w,
        ));
    }
    out
}

/// The key hint of Flow (`flow`), Flags or the Apps page; `tabs` the digits.
pub fn hint(on: &str, tabs: &str) -> String {
    match on {
        "flags" => format!("<-/-> view  r refresh  {tabs} tabs  q quit"),
        "flow" => format!(
            "<-/-> view  [ ] project  w window  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
        ),
        _ => format!(
            "<-/-> view  Enter log  / query  f state  s sort  S asc/desc  x clear  o open run  r refresh  {tabs} tabs  q quit"
        ),
    }
}

/// Releases > Timeline as `page::flow` describes it.
pub fn flow_page(f: Flow, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    drawn(page::flow(f, now), p, w)
}

/// Releases > Flags: where they are (`page::flags_elsewhere`), since the flags are Forgejo's and
/// the cluster's reads, which only agent-web makes.
pub fn flags_page(p: Palette, w: usize) -> Vec<Line<'static>> {
    drawn([page::flags_elsewhere(None)], p, w)
}

fn drawn(
    sections: impl IntoIterator<Item = hub_core::view::Section>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let (d, mut out) = (Draw::plain(p, w), vec![]);
    for s in sections {
        d.section(&s, &mut out);
    }
    out
}

#[cfg(test)]
mod tests;
