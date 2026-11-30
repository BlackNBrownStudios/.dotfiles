//! The Releases page: every app from `hub_core::releases::read` on the shared data table
//! (`datatable`: `/` query, `f` state, `s`/`S` sort, `x` clear), one row each with what is live
//! where it matters most. The opened app's pane lists its headline env's channels, its other envs
//! under a fold (`F`), then its changelog. The page is the layout's inner tabs (Apps and Release
//! runs, `hub_core::layout`), switched with Left/Right.

use hub_core::app_status::AppStatus;
use hub_core::builds::Builds;
use hub_core::display::fmt::{age, counted, dur_secs};
use hub_core::lanes::Flow;
use hub_core::layout;
use hub_core::releases::{App, Changelog, Deploy, Level, Release, Releases, STALE_SECS};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{clock, Palette};
use crate::projtab::wrapped;

/// A line's colour where only trouble is coloured: a green line would shout.
pub(crate) fn alert(l: Level, p: Palette) -> Style {
    if l == Level::Ok {
        Style::default()
    } else {
        level(l, p)
    }
}

/// `App::COLUMNS` in capitals, in its order, the sort mark placed by that index; `project` is
/// drawn as APP and `live` as DEPLOYED (a deploy is not the app being live). `channel` and `id`
/// filter without a column: the pane says them.
const HEADER: [&str; 8] = [
    "APP",
    "STAGE",
    "DEPLOYED",
    "STATUS",
    "CHECKS",
    "CHANNELS",
    "RELEASED",
    "LAST DEPLOY",
];
/// The width of the pane's labels, as the longest one.
const LABEL: usize = 9;
/// APP and DEPLOYED at 80 columns and at their widest: each takes half of whatever a wider
/// terminal adds.
const APP_FIT: (usize, usize) = (16, 26);
const LIVE_FIT: (usize, usize) = (16, 28);
/// `draft`, `alpha`: the ladder's longest word.
const STAGE_CAP: usize = 5;
const STATUS_CAP: usize = 10;
/// `Partial outage: chat`; more names clip, the app page lists them.
const CHECKS_CAP: usize = 22;
/// `2 not read, 4 ok, 1 released`.
const CHANNELS_CAP: usize = 28;
/// `v1.19.0 10-27 15:02`; a longer build tag clips.
const RELEASED_CAP: usize = 24;
/// `10-26 15:02 fail`.
const LAST_DEPLOY_CAP: usize = 16;
/// How many releases the pane lists before it says how many more there are.
const HISTORY_LINES: usize = 8;

/// How many of an opened app's build runs the pane lists; the web lists them all.
const BUILD_LINES: usize = 6;

/// A read for the opened app's pane (its changelog, its status): whose it is, whether a worker
/// is still on it (one at a time, so holding a key over many apps asks for the last one only),
/// what came back, None while it is being read, and when it came back.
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

impl Default for ReleasesView {
    fn default() -> Self {
        ReleasesView {
            table: DataTable::default(),
            open: false,
            down: 0,
            others: false,
            cl: PaneRead::default(),
            st: PaneRead::default(),
            rel: PaneRead::default(),
            ver: PaneRead::default(),
            inner: "",
            want: None,
            flow_project: String::new(),
            flow_window: String::new(),
            flow_down: 0,
        }
    }
}

/// Releases' layout entry: its inner tabs.
pub fn tab() -> &'static layout::Tab {
    layout::resolve("releases").expect("releases is a tab")
}

/// The Releases sections that need a look, for the counts on their inner tabs: a bad app.
pub fn flagged(s: &Releases) -> Vec<&'static str> {
    let mut out = vec![];
    if s.needs_look() {
        out.push("table");
    }
    out
}

/// The Apps page's last line: Release runs as a linked count to Infra's Runs under `release:*`
/// (`hub_core::builds::Builds::release_line`). A runs read that has not landed says so, never zero.
pub fn footer(b: Option<&Builds>, p: Palette) -> Line<'static> {
    let line = b.map_or_else(
        || {
            hub_core::count_line::CountLine::unread(
                "Release runs",
                hub_core::links::Link::to(hub_core::links::Kind::ReleaseRuns, ""),
            )
        },
        Builds::release_line,
    );
    let to = line
        .link
        .tab_args()
        .map_or(String::new(), |(t, a)| format!("  (hub --tab {t} --q '{a}')"));
    Line::from(vec![
        Span::styled(line.says, level(line.level, p)),
        Span::styled(to, p.dim()),
    ])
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
    Release(String, Result<hub_core::release_page::Page, String>),
    Version(String, Result<hub_core::version_page::Page, String>),
}

impl ReleasesView {
    /// Take a page read into the pane it was read for (`PaneRead::answer`).
    pub fn answer(&mut self, r: PageRead) {
        match r {
            PageRead::Release(want, r) => self.rel.answer(&want, r),
            PageRead::Version(want, r) => self.ver.answer(&want, r),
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
        layout::inner_tab(tab(), Some(self.inner)).map_or("", |i| i.id)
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
        let Some(Ok(c)) = &self.cl.read else {
            return None;
        };
        c.neighbour(by).map(String::from)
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

    /// Move the selection to the row with this id (or the app a page link named) after a read,
    /// or keep the index in range.
    pub fn reselect(&mut self, s: &Releases, id: Option<RowId>) {
        let id = self.want.take().or(id);
        let rows = self.shown(s);
        self.table.reselect(&rows, id, |a, id| a.project == *id);
    }

    /// The tab's question, the summary with the snapshot's age, the channels it could not read,
    /// the view, and what stopped a read.
    pub fn status(&self, s: &Releases, p: Palette, now: i64) -> Vec<Line<'static>> {
        let mut head = vec![Span::styled(s.summary.clone(), p.head())];
        if s.at > 0 {
            let age = age(now - s.at);
            head.push(Span::styled(
                format!("  refreshed {} ({age} ago)", clock(s.at, now)),
                if s.stale(now) { p.warn() } else { p.dim() },
            ));
        }
        if s.stale(now) {
            head.push(Span::styled(
                format!("  older than {}", age(STALE_SECS)),
                p.warn(),
            ));
        }
        let mut spans = self.table.status(&s.apps, p);
        spans.push(Span::styled(
            format!("    {} of {}", self.shown(s).len(), s.apps.len()),
            p.dim(),
        ));
        let mut out = vec![Line::styled(s.question.clone(), p.head()), Line::from(head)];
        if !s.gaps.is_empty() {
            out.push(Line::styled(s.gaps.clone(), p.warn()));
        }
        out.push(Line::from(spans));
        if !s.coverage.is_empty() {
            out.push(Line::styled(format!("coverage: {}", s.coverage), p.dim()));
        }
        if !s.errors.is_empty() {
            out.push(Line::styled(
                format!("unread: {}", s.errors.join("; ")),
                p.warn(),
            ));
        }
        out
    }

    /// The table: a header line, then one line per shown app. `sel` marks the selected row.
    pub fn table(&self, s: &Releases, p: Palette, w: usize, sel: bool) -> Vec<Line<'static>> {
        let rows = self.shown(s);
        if rows.is_empty() {
            let says = if s.apps.is_empty() {
                "no apps"
            } else {
                "no app matches (/ query, f state, x clears)"
            };
            return vec![Line::styled(says, p.dim())];
        }
        let spare = w.saturating_sub(80) / 2;
        let fit = |(least, most): (usize, usize)| (least + spare).min(most);
        // The mark of a column with no header (`channel`, `id`) has nothing to sit on.
        let mark = self.table.mark::<App>().filter(|(i, _)| *i < HEADER.len());
        let mut out = Table {
            header: HEADER.to_vec(),
            rows: rows.iter().map(|a| row(a, p)).collect(),
            // Columns drop from the end of `keep` when narrow: LAST DEPLOY (blank until a recorder writes), then RELEASED.
            keep: vec![0, 3, 4, 2, 1, 5, 6, 7],
            right: vec![],
            cap: vec![
                (0, fit(APP_FIT)),
                (1, STAGE_CAP),
                (2, fit(LIVE_FIT)),
                (3, STATUS_CAP),
                (4, CHECKS_CAP),
                (5, CHANNELS_CAP),
                (6, RELEASED_CAP),
                (7, LAST_DEPLOY_CAP),
            ],
            mark,
            ..Default::default()
        }
        .fit(w, p.head());
        if sel {
            self.table.style(&mut out, p);
        }
        out
    }
}

fn row(a: &App, p: Palette) -> Vec<Cell> {
    let tinted = |text: &str, l: Level| match l {
        Level::Ok => text.to_string().into(),
        l => cell(text.to_string(), level(l, p)),
    };
    let channels = if a.unread > 0 {
        cell(a.channels_text.clone(), p.warn())
    } else {
        a.channels_text.clone().into()
    };
    vec![
        a.project.clone().into(),
        if a.stage.is_empty() {
            cell("-".to_string(), p.dim())
        } else {
            tinted(&a.stage, a.stage_level)
        },
        a.live_text.clone().into(),
        cell(a.status_text.clone(), level(a.level, p)),
        // `no check` is the blank; `not read` is a failed read and keeps its amber.
        if a.checks.says == "no check" {
            cell(a.checks.says.clone(), p.dim())
        } else {
            tinted(&a.checks.says, a.checks.level)
        },
        channels,
        cell(a.released_text.clone(), p.dim()),
        tinted(&a.last_deploy_text, a.deploy_level),
    ]
}

/// One side's pane line: the value, where it was read from, then its image or what failed.
fn side(s: &hub_core::releases::Side, text: &str) -> String {
    let mut out = format!("{text} from {}", s.source);
    if let Some(i) = &s.image {
        out += &format!(", image {i}");
    }
    if let Some(e) = &s.error {
        out += &format!(": {e}");
    }
    out
}

/// One deployment on one pane line: when, what, how it ended, the run that proves it.
fn deploy_line(d: &Deploy, now: i64) -> String {
    let mut out = format!("{} {} {}", clock(d.at, now), d.version, d.state);
    if let Some(u) = &d.url {
        out += &format!(" {u}");
    }
    out
}

/// One channel in the pane: its label and status, then each part that has anything to say,
/// indented under it and wrapped to `w`.
fn channel(r: &Release, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut status = r.status_text.clone();
    if let Some(t) = r.drift_since {
        status += &format!(" since {}", clock(t, now));
    }
    if let Some(t) = r.probed_at {
        status += &format!(", probed {}", clock(t, now));
    }
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(format!("  {}  ", r.label), p.head()),
            Span::styled(status, level(r.level, p)),
        ]),
        w,
    )];
    let mut part = |label: &str, text: &str, style: Style| {
        out.extend(wrapped(&format!("    {label:<LABEL$} "), text, style, p, w));
    };
    let plain = Style::default();
    part("Pinned", &side(&r.pinned, &r.pinned_text), plain);
    part("Live", &side(&r.live, &r.live_text), plain);
    if let Some(t) = &r.tag {
        part("Tag", t, plain);
    }
    if let Some(e) = &r.deploys.error {
        part("Deploys", &format!("{e} ({})", r.deploys.source), p.warn());
    }
    if let Some(v) = &r.deploys.prev {
        part("Prev", v, plain);
    }
    for d in &r.deploys.history {
        let style = if d.failed() { p.warn() } else { plain };
        part("Deploy", &deploy_line(d, now), style);
    }
    if let Some(t) = &r.place {
        part("Where", t, plain);
    }
    for t in &r.telemetry {
        let since = t
            .since
            .map_or(String::new(), |at| format!(" since {}", clock(at, now)));
        part(
            "Watch",
            &format!("{} {}{since}", t.watch, t.state),
            alert(t.level, p),
        );
    }
    if !r.deps.is_empty() {
        part("Deps", &r.deps_text, plain);
    }
    out
}

/// A release's page atop the app's pane, as `hub_core::release_page::lines` says it, or why not.
pub fn release(
    want: &str,
    read: Option<&Result<hub_core::release_page::Page, String>>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    page_lines("release", want, read, hub_core::release_page::lines, p, w)
}

/// A version's page atop the pane, as `hub_core::version_page::lines` says it, or why not.
pub fn version(
    want: &str,
    read: Option<&Result<hub_core::version_page::Page, String>>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    page_lines("version", want, read, hub_core::version_page::lines, p, w)
}

fn page_lines<T>(
    word: &str,
    want: &str,
    read: Option<&Result<T, String>>,
    lines: fn(&T) -> Vec<String>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = match read {
        None => vec![Line::styled(
            format!("> {word} {want}: reading..."),
            p.dim(),
        )],
        Some(Err(e)) => vec![Line::styled(format!("> {word} {want}: {e}"), p.warn())],
        Some(Ok(page)) => lines(page)
            .into_iter()
            .enumerate()
            .map(|(i, l)| {
                clip_line(
                    Line::styled(l, if i == 0 { p.head() } else { Style::default() }),
                    w,
                )
            })
            .collect(),
    };
    out.push(Line::default());
    out
}

/// The Builds row: how many runs joined to a tag, and how many are still going.
fn builds_line(n: usize, live: usize) -> String {
    match (n, live) {
        (0, _) => "no build run joined to a tag in the last 30 days".to_string(),
        (n, 0) => counted(n, "run"),
        (n, l) => format!("{}, {l} in progress", counted(n, "run")),
    }
}

/// The pane: the app's word and its channels, the headline env's channels, the other envs under
/// a fold (`others` unfolds them), then the app's changelog (`cl`, None while it is being read).
pub fn detail(
    a: &App,
    others: bool,
    p: Palette,
    now: i64,
    w: usize,
    cl: Option<&Result<Changelog, String>>,
    st: Option<&Result<AppStatus, String>>,
) -> Vec<Line<'static>> {
    let says = if hub_core::releases::blank(&a.live_text) {
        a.status_text.clone()
    } else {
        format!("{}, {}", a.live_text, a.status_text)
    };
    let mut out = vec![
        clip_line(
            Line::from(vec![
                Span::styled(format!("> {}  ", a.project), p.head()),
                Span::styled(says, level(a.level, p)),
            ]),
            w,
        ),
        clip_line(
            Line::styled(format!("  channels {}", a.channels_text), p.dim()),
            w,
        ),
        clip_line(
            Line::styled(
                format!("  stage {}", a.stage_text),
                match a.stage_level {
                    Level::Ok => p.dim(),
                    l => level(l, p),
                },
            ),
            w,
        ),
    ];
    if !a.coverage_text.is_empty() {
        out.push(clip_line(
            Line::styled(format!("  coverage {}", a.coverage_text), p.dim()),
            w,
        ));
    }
    out.extend(status(st, p, now, w));
    let (lead, rest) = a.channels.split_at(a.lead.min(a.channels.len()));
    for r in lead {
        out.extend(channel(r, p, now, w));
    }
    if !rest.is_empty() {
        let n = rest.len();
        // The key sits by the count, so a narrow pane clips the envs, not how to open them.
        let spans = vec![
            Span::styled(
                format!(
                    "{} {} (F)",
                    if others { "-" } else { "+" },
                    counted(n, "other channel")
                ),
                p.head(),
            ),
            Span::styled(format!("  {}", a.others_text), p.dim()),
        ];
        out.push(clip_line(Line::from(spans), w));
        if others {
            for r in rest {
                out.extend(channel(r, p, now, w));
            }
        }
    }
    let plain = Style::default();
    // The releases, newest first: when each was tagged, the one before it, where it reached
    // (hub_core::release_graph), as the web's history table says them.
    if a.history.is_empty() {
        out.extend(wrapped(
            &format!("  {:<LABEL$} ", "Releases"),
            "no tags read",
            p.dim(),
            p,
            w,
        ));
    } else {
        let kind = match a.line.as_str() {
            "build" => "build tags (no release tag yet)",
            _ => "release tags",
        };
        out.extend(wrapped(
            &format!("  {:<LABEL$} ", "Releases"),
            &format!("{} {kind}", a.history.len()),
            p.dim(),
            p,
            w,
        ));
        for h in a.history.iter().take(HISTORY_LINES) {
            let line = format!(
                "    {}  {}  prev {}  reached {}  prs {}  rows {}",
                h.tag, h.at_text, h.prev_text, h.reached_text, h.prs_text, h.rows_text
            );
            let style = if h.reached.is_empty() { p.dim() } else { plain };
            out.push(clip_line(Line::styled(line, style), w));
        }
        if a.history.len() > HISTORY_LINES {
            let more = a.history.len() - HISTORY_LINES;
            out.push(Line::styled(
                format!("    and {more} older; [ ] walks them in the changelog"),
                p.dim(),
            ));
        }
    }
    // The build runs joined to its tags, newest first, as the web's Builds table says them.
    let live = a.builds.iter().filter(|b| b.live).count();
    out.extend(wrapped(
        &format!("  {:<LABEL$} ", "Builds"),
        &builds_line(a.builds.len(), live),
        p.dim(),
        p,
        w,
    ));
    for b in a.builds.iter().take(BUILD_LINES) {
        let line = format!(
            "    {}  {}  {}  {} - {}",
            b.tag, b.workflow, b.state_text, b.started_text, b.ended_text
        );
        out.push(clip_line(Line::styled(line, level(b.level, p)), w));
    }
    if a.builds.len() > BUILD_LINES {
        let more = a.builds.len() - BUILD_LINES;
        out.push(Line::styled(format!("    and {more} older"), p.dim()));
    }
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
                    c.tag, c.range, c.source
                ),
                plain,
            );
            if c.text.is_empty() {
                out.extend(wrapped(
                    "    ",
                    &format!("no merged PRs in {}", c.range),
                    p.dim(),
                    p,
                    w,
                ));
            }
            for line in c.text.lines() {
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
            Line::styled(format!("    {}  {}", part.label, part.text), style),
            w,
        ));
    }
    for e in &s.errors {
        out.push(clip_line(Line::styled(format!("    {e}"), p.warn()), w));
    }
    for c in &s.checks {
        let ups: Vec<String> = c.uptime.iter().map(|(k, v)| format!("{k} {v}")).collect();
        out.push(clip_line(
            Line::from(vec![
                Span::styled(format!("    {}  ", c.name), Style::default()),
                Span::styled(c.state.clone(), level(c.level, p)),
                Span::styled(format!("  {}  {}", ups.join("  "), c.latency_text), p.dim()),
            ]),
            w,
        ));
        let room = w.saturating_sub(6).min(c.days.len());
        let marks: Vec<Span> = c.days[c.days.len() - room..]
            .iter()
            .map(|d| match (d.ok, d.fail) {
                (_, f) if f > 0 => Span::styled("x", p.warn()),
                (0, _) => Span::styled(".", p.dim()),
                _ => Span::styled("|", level(Level::Ok, p)),
            })
            .collect();
        out.push(Line::from([vec![Span::raw("    ")], marks].concat()));
    }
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
            Line::styled(format!("    {}  {}", i.check, i.text), style),
            w,
        ));
    }
    out
}

/// A Flow key (`lanes::KEYS`) as the bar's character and its style.
fn flow_mark(key: &str, p: Palette) -> (char, Style) {
    match key {
        "green" => ('=', p.good()),
        "red" => ('X', p.bad()),
        "running" => ('>', p.warn()),
        "queued" => ('~', p.warn()),
        "tag" => ('T', p.head()),
        "reached" => ('^', p.head()),
        _ => ('-', p.dim()),
    }
}

/// The lane labels' width: a third of the line, at least 16 and at most 40 columns.
const FLOW_LABEL: (usize, usize) = (16, 40);

/// The key hint of Flow (`flow`) or the Apps page; `tabs` the digits.
pub fn hint(on: &str, tabs: &str) -> String {
    match on {
        "flow" => format!(
            "<-/-> view  [ ] project  w window  j/k PgUp/PgDn scroll  r refresh  {tabs} tabs  q quit"
        ),
        _ => format!(
            "<-/-> view  Enter log  / query  f state  s sort  S asc/desc  x clear  o open run  r refresh  {tabs} tabs  q quit"
        ),
    }
}

/// Releases > Flow as text (`hub_core::lanes`): the project, window and key, then the CI lanes
/// and the Release lanes, each a label and a bar of `lanes::cells` (one character a cell, the
/// worst key in it), or the line saying why a part is empty, over a time axis.
pub fn flow_lines(f: &Flow, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let lw = (w / 3).clamp(FLOW_LABEL.0, FLOW_LABEL.1);
    let bar = w.saturating_sub(lw + 1).max(10);
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(f.project.clone(), p.head()),
            Span::styled(
                format!(
                    "  window {}  ({} projects, [ ] project, w window)",
                    f.window,
                    f.projects.len()
                ),
                p.dim(),
            ),
        ]),
        w,
    )];
    let mut key: Vec<Span> = vec![];
    for (k, says) in &f.keys {
        let (c, st) = flow_mark(k, p);
        key.push(Span::styled(c.to_string(), st));
        key.push(Span::styled(format!(" {says}  "), p.dim()));
    }
    out.push(clip_line(Line::from(key), w));
    if !f.clipped.is_empty() {
        out.push(clip_line(Line::styled(f.clipped.clone(), p.warn()), w));
    }
    for e in &f.errors {
        out.push(clip_line(Line::styled(e.clone(), p.warn()), w));
    }
    let axis = {
        // A day pair that ended before now ends the axis on its own clock.
        let b = if f.t1 + 60 >= now {
            "now".to_string()
        } else {
            // t1 is the next midnight: the axis ends on the last day's last minute.
            clock(f.t1 - 60, now)
        };
        let a = clock(f.t0, now);
        let gap = bar.saturating_sub(a.len() + b.len());
        Line::styled(
            format!("{:lw$} {a}{:gap$}{b}", "", "", lw = lw, gap = gap),
            p.dim(),
        )
    };
    for (title, lanes, empty) in [
        ("CI", &f.ci, &f.ci_empty),
        ("Release", &f.release, &f.release_empty),
    ] {
        out.push(Line::default());
        out.push(Line::styled(format!("{title} ({})", lanes.len()), p.head()));
        if lanes.is_empty() {
            out.push(Line::styled(format!("  {empty}"), p.dim()));
            continue;
        }
        for l in lanes {
            let label = format!("{} {}", l.label, l.sub);
            let mut spans = vec![Span::raw(format!(
                "{:lw$} ",
                crate::fit::clip(&label, lw),
                lw = lw
            ))];
            // One span a run of cells of one key.
            let cells = hub_core::lanes::cells(l, f.t0, f.t1, bar);
            for g in cells.chunk_by(|a, b| a == b) {
                let (ch, st) = g[0].map_or((' ', p.dim()), |k| flow_mark(k, p));
                spans.push(Span::styled(ch.to_string().repeat(g.len()), st));
            }
            out.push(clip_line(Line::from(spans), w));
        }
        out.push(axis.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::releases::read;
    use hub_core::session_actions::Runner;

    struct Fake(String);
    impl Runner for Fake {
        fn run(&self, _: &[String]) -> Result<String, String> {
            Ok(self.0.clone())
        }
    }

    const AT: i64 = 1_794_002_400;

    /// binks: prod read and ok, its Steam beta not read. The portfolio: one prod channel in
    /// drift with a tripped watch.
    fn sample() -> Releases {
        let row = |project: &str, id: &str, status: &str| {
            serde_json::json!({
                "project": project, "id": id, "channel": "prod", "implicit": false,
                "pinned": {"value": "v1.2.3", "source": "manifest"},
                "live": {"value": "v1.2.2", "source": "k8s", "image": "reg/app:v1.2.2"},
                "status": status, "probed_at": AT,
                "telemetry": [{"watch": "pmp-probe", "state": "TRIP", "since": AT}],
                "deps": ["unity-core"], "drift_since": AT,
            })
        };
        let mut green = row("binks", "binks-prod", "ok");
        green["telemetry"] = serde_json::json!([]);
        green["drift_since"] = serde_json::Value::Null;
        green["live"]["value"] = "v1.2.3".into();
        let steam = serde_json::json!({
            "project": "binks", "id": "binks-steam-beta", "channel": "beta", "implicit": false,
            "pinned": {"value": null, "source": "tag"},
            "live": {"value": null, "source": "steam", "error": "steam GetAppBetas failed"},
            "status": "unknown",
        });
        let raw = serde_json::json!({
            "generated_epoch": AT,
            "rows": [green, steam, row("kenneth-black-portfolio", "portfolio-preview-eu-west", "drift")],
        });
        read(&Fake(raw.to_string()), &[])
    }

    fn app<'a>(s: &'a Releases, project: &str) -> &'a App {
        s.apps.iter().find(|a| a.project == project).unwrap()
    }

    fn text(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn flow_draws_a_lane_a_workflow_with_its_runs_marked_by_state_and_says_why_release_is_empty() {
        use hub_core::builds::{Builds, Run};
        let run = |id, workflow: &str, state: &str, ago| Run {
            repo: "Org/flowprobe".into(),
            id,
            workflow: workflow.into(),
            state: state.into(),
            started: AT - ago,
            took: Some(600),
            ..Default::default()
        };
        let b = Builds {
            rows: vec![
                run(1, "Checks", "green", 80_000),
                run(2, "Checks", "red", 3_000),
            ],
            ..Default::default()
        };
        let mut v = ReleasesView::default();
        v.flow_ask("flowprobe 24h");
        let f = v.flow(&b, &Releases::default(), AT);
        let out: Vec<String> = flow_lines(&f, Palette { no_color: true }, AT, 100)
            .iter()
            .map(text)
            .collect();
        assert!(out[0].starts_with("flowprobe  window 24h"), "{out:?}");
        let lane = out
            .iter()
            .find(|l| l.starts_with("Checks"))
            .expect("a Checks lane");
        assert!(
            lane.contains('=') && lane.contains('X') && lane.find('=') < lane.find('X'),
            "green then red, oldest left: {lane}"
        );
        assert!(out.iter().any(|l| l == "CI (1)"), "{out:?}");
        assert!(out.iter().any(|l| l == "  no release joins"), "{out:?}");
        assert!(
            out.iter().any(|l| l.trim_end().ends_with("now")),
            "an axis: {out:?}"
        );
    }

    #[test]
    fn flow_takes_a_day_pair_says_what_it_clipped_ends_its_axis_there_and_w_leaves_it_for_the_names(
    ) {
        let mut v = ReleasesView::default();
        // A word that is a day pair is the window, in either order with the project.
        v.flow_ask("2000-01-01..2000-01-05 flowprobe");
        assert_eq!(
            (v.flow_project.as_str(), v.flow_window.as_str()),
            ("flowprobe", "2000-01-01..2000-01-05")
        );
        let f = v.flow(&Default::default(), &Releases::default(), AT);
        let out: Vec<String> = flow_lines(&f, Palette { no_color: true }, AT, 100)
            .iter()
            .map(text)
            .collect();
        assert!(
            out.iter()
                .any(|l| l.starts_with("2000-01-01..2000-01-05 is outside the ledger's 30 days")),
            "{out:?}"
        );
        // An old pair is the default window, so the axis ends now; a pair ending before now ends on its own day.
        let ended = Flow {
            window: "x".into(),
            t0: AT - 3 * 86_400,
            t1: AT - 2 * 86_400,
            ci: vec![hub_core::lanes::Lane {
                label: "Checks".into(),
                sub: "1 run".into(),
                segs: vec![],
            }],
            ..Default::default()
        };
        let lines: Vec<String> = flow_lines(&ended, Palette { no_color: true }, AT, 100)
            .iter()
            .map(text)
            .collect();
        assert!(
            lines.iter().all(|l| !l.trim_end().ends_with("now")),
            "{lines:?}"
        );
        // The default (nothing set) is drawn as 7d, so w goes on to 30d; a pair starts the names over.
        let mut d = ReleasesView::default();
        d.flow_next_window();
        assert_eq!(d.flow_window, "30d");
        assert!(
            lines.iter().any(|l| l
                .trim_end()
                .ends_with(&crate::fmt::clock(ended.t1 - 60, AT))),
            "a pair ends its axis on its last minute: {lines:?}"
        );
        v.flow_next_window();
        assert_eq!(v.flow_window, "24h", "from a pair w starts the names over");
        v.flow_next_window();
        v.flow_next_window();
        v.flow_next_window();
        assert_eq!(v.flow_window, "24h", "24h, 7d, 30d, then round");
    }

    #[test]
    fn the_header_is_hub_cores_columns() {
        use hub_core::table::Row;
        let lower: Vec<String> = HEADER
            .iter()
            .map(|h| {
                h.to_lowercase()
                    .replace(' ', "_")
                    .replace("app", "project")
                    .replace("deployed", "live")
            })
            .collect();
        let all = App::COLUMNS;
        assert_eq!(lower, all[..HEADER.len()]);
        assert_eq!(all[HEADER.len()..], ["channel", "id"]);
    }

    #[test]
    fn the_status_counts_apps_names_what_it_could_not_read_and_says_the_snapshots_age() {
        let (s, p) = (sample(), Palette::default());
        let st = ReleasesView::default().status(&s, p, AT + 120);
        assert_eq!(
            text(&st[0]),
            "What is deployed where, and which builds made it?"
        );
        assert!(
            text(&st[1]).starts_with("2 apps: 1 drift, 1 ok"),
            "{}",
            text(&st[1])
        );
        assert!(text(&st[1]).contains("(2m ago)"), "{}", text(&st[1]));
        assert!(!text(&st[1]).contains("older than"));
        assert_eq!(
            text(&st[2]),
            "1 channel not read: steam GetAppBetas failed (1)"
        );
        assert_eq!(st[2].style, p.warn());
        assert!(text(&st[3]).ends_with("2 of 2"), "{}", text(&st[3]));
    }

    #[test]
    fn a_stale_snapshot_is_said_in_amber() {
        let (s, p) = (sample(), Palette::default());
        let st = ReleasesView::default().status(&s, p, AT + STALE_SECS + 1);
        assert!(text(&st[1]).contains("older than 1h"), "{}", text(&st[1]));
        assert_eq!(st[1].spans[2].style, p.warn());
    }

    #[test]
    fn a_failed_read_names_the_error_and_draws_no_rows() {
        let s = Releases {
            summary: "not read".into(),
            errors: vec!["release-state show: no snapshot yet".into()],
            ..Default::default()
        };
        let v = ReleasesView::default();
        let st = v.status(&s, Palette::default(), AT);
        assert_eq!(text(&st[3]), "unread: release-state show: no snapshot yet");
        assert_eq!(
            text(&v.table(&s, Palette::default(), 80, false)[0]),
            "no apps"
        );
    }

    #[test]
    fn each_app_is_one_row_that_fits_eighty_columns_with_what_is_live() {
        let s = sample();
        let t = ReleasesView::default().table(&s, Palette::default(), 80, false);
        let head = text(&t[0]);
        for col in ["APP", "STAGE", "DEPLOYED", "STATUS", "CHANNELS"] {
            assert!(head.contains(col), "{head}");
        }
        assert_eq!(t.len(), 3, "a header and one row per app, not per channel");
        assert!(t.iter().all(|l| text(l).chars().count() <= 80));
        let binks = t.iter().map(text).find(|l| l.contains("binks ")).unwrap();
        assert!(
            binks.contains("v1.2.3 prod")
                && binks.contains("ok")
                && binks.contains("1 not read, 1 ok"),
            "{binks}"
        );
        assert!(
            text(&t[1]).contains("drift"),
            "drift first: {}",
            text(&t[1])
        );
    }

    #[test]
    fn a_wide_table_shows_the_last_deploy() {
        let mut s = sample();
        s.apps[0].last_deploy_text = "11-06 15:00 ok".into();
        let wide = ReleasesView::default().table(&s, Palette::default(), 160, false);
        assert!(text(&wide[0]).contains("LAST DEPLOY"), "{}", text(&wide[0]));
        assert!(
            text(&wide[1]).contains("11-06 15:00 ok"),
            "{}",
            text(&wide[1])
        );
    }

    #[test]
    fn a_channel_not_read_tints_the_channels_cell_amber_and_drift_the_status_red() {
        let (s, p) = (sample(), Palette::default());
        let cells = row(app(&s, "binks"), p);
        assert_eq!(cells[5].style, p.warn());
        assert_eq!(cells[3].style, p.good());
        let drift = row(app(&s, "kenneth-black-portfolio"), p);
        assert_eq!(drift[3].style, p.bad());
        assert_eq!(drift[5].style, Style::default());
        // CHECKS not read is amber, never dimmed to look like a blank; `no check` is the blank.
        assert_eq!(cells[4].style, p.warn());
        let mut down = app(&s, "binks").clone();
        down.checks.says = "no check".into();
        assert_eq!(row(&down, p)[4].style, p.dim());
        down.checks = hub_core::releases::Badge {
            says: "Down".into(),
            level: Level::Bad,
        };
        assert_eq!(row(&down, p)[4].style, p.bad());
    }

    #[test]
    fn an_app_with_no_lab_stage_says_a_dim_dash_as_the_web_does() {
        let (s, p) = (sample(), Palette::default());
        let mut a = app(&s, "binks").clone();
        a.stage = String::new();
        let cells = row(&a, p);
        assert_eq!((cells[1].text.as_str(), cells[1].style), ("-", p.dim()));
    }

    #[test]
    fn a_new_snapshot_keeps_the_selected_app() {
        let s = sample();
        let mut v = ReleasesView::default();
        v.table.view.sort = "project".into();
        v.table.view.dir = hub_core::table::Dir::Asc;
        v.reselect(&s, Some("kenneth-black-portfolio".into()));
        assert_eq!(v.table.sel, 1);
        v.table.sel = 9;
        v.reselect(&s, Some("gone".into()));
        assert_eq!(v.table.sel, 1);
    }

    #[test]
    fn a_query_finds_an_app_by_a_channel_it_folds() {
        let s = sample();
        let mut v = ReleasesView::default();
        v.table.view.q = "binks-steam-beta".into();
        let shown = v.shown(&s);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].project, "binks");
    }

    fn pane(
        a: &App,
        others: bool,
        cl: Option<&Result<Changelog, String>>,
        w: usize,
    ) -> Vec<String> {
        detail(a, others, Palette::default(), AT, w, cl, None)
            .iter()
            .map(text)
            .collect()
    }

    #[test]
    fn the_pane_says_the_apps_checks_as_its_web_page_does() {
        use hub_core::app_status::{AppStatus, Check, Day, Incident};
        let day = |ok, fail| Day {
            at: AT,
            ok,
            fail,
            text: String::new(),
        };
        let st = AppStatus {
            app: "alpha".into(),
            groups: vec!["alpha".into(), "alpha-beta".into()],
            unchecked: vec!["alpha-beta".into()],
            banner: "Partial outage: api".into(),
            level: Level::Bad,
            newest: Some(AT - 120),
            context: vec![hub_core::session_page::Part::new("Firing", "alpha-spend").warn(true)],
            checks: vec![Check {
                name: "api".into(),
                group: "alpha".into(),
                state: "Down".into(),
                level: Level::Bad,
                uptime: vec![("24h".into(), "50%".into())],
                days: vec![day(0, 0), day(288, 0), day(280, 8)],
                latency: vec![],
                latency_text: "p50 80ms, p95 120ms".into(),
            }],
            incidents: vec![Incident {
                check: "api".into(),
                from: AT - 600,
                to: None,
                fails: 3,
                text: "down, ongoing".into(),
            }],
            monitor: None,
            errors: vec![],
            at: AT,
        };
        let s = sample();
        let lines: Vec<String> = detail(
            app(&s, "binks"),
            false,
            Palette::default(),
            AT,
            100,
            None,
            Some(&Ok(st)),
        )
        .iter()
        .map(text)
        .collect();
        let all = lines.join("\n");
        assert!(
            all.contains("Checks    Partial outage: api, checked"),
            "{all}"
        );
        assert!(
            all.contains("api  Down  24h 50%  p50 80ms, p95 120ms"),
            "{all}"
        );
        assert!(
            all.contains("    .|x"),
            "one mark a day, oldest first: {all}"
        );
        assert!(all.contains("no Gatus check yet: alpha-beta"), "{all}");
        assert!(all.contains("    Firing  alpha-spend"), "{all}");
        assert!(all.contains("api  down, ongoing"), "{all}");
        let unread: Vec<String> = detail(
            app(&s, "binks"),
            false,
            Palette::default(),
            AT,
            100,
            None,
            Some(&Err("CC_VM_SERVICE is not set".into())),
        )
        .iter()
        .map(text)
        .collect();
        assert!(unread
            .iter()
            .any(|l| l.contains("not read: CC_VM_SERVICE is not set")));
    }

    #[test]
    fn the_pane_shows_the_headline_env_and_folds_the_others_until_f() {
        let s = sample();
        let binks = app(&s, "binks");
        let shut = pane(binks, false, None, 80);
        assert_eq!(shut[0], "> binks  v1.2.3 prod, ok");
        assert_eq!(shut[1], "  channels 1 not read, 1 ok");
        assert_eq!(shut[2], "  stage not read");
        assert!(
            shut.iter().any(|l| l.starts_with("  prod binks-prod")),
            "{shut:?}"
        );
        let fold = shut
            .iter()
            .find(|l| l.starts_with("+ 1 other channel"))
            .unwrap();
        assert_eq!(fold, "+ 1 other channel (F)  beta 1 not read");
        assert!(
            !shut.iter().any(|l| l.contains("binks-steam-beta")),
            "{shut:?}"
        );
        let open = pane(binks, true, None, 80);
        assert!(
            open.iter().any(|l| l.starts_with("- 1 other channel")),
            "{open:?}"
        );
        let beta = open
            .iter()
            .position(|l| l.contains("binks-steam-beta"))
            .unwrap();
        assert!(open[beta].contains("not read"), "{}", open[beta]);
        assert!(
            open[beta..]
                .iter()
                .any(|l| l.contains("steam GetAppBetas failed")),
            "{open:?}"
        );
    }

    #[test]
    fn the_pane_says_both_sides_every_watch_and_the_deps() {
        let s = sample();
        let lines = pane(app(&s, "kenneth-black-portfolio"), false, None, 60);
        assert!(lines.iter().any(|l| l.contains("drift since")), "{lines:?}");
        assert!(lines
            .iter()
            .any(|l| l.contains("Pinned") && l.contains("v1.2.3 from manifest")));
        assert!(lines
            .iter()
            .any(|l| l.contains("Live") && l.contains("image")));
        assert!(lines
            .iter()
            .any(|l| l.contains("Watch") && l.contains("pmp-probe TRIP")));
        assert!(lines
            .iter()
            .any(|l| l.contains("Deps") && l.contains("unity-core")));
        assert!(
            !lines.iter().any(|l| l.contains("other channel")),
            "one env, no fold"
        );
        assert!(lines.iter().all(|l| l.chars().count() <= 60), "{lines:?}");
    }

    fn changelog(tag: &str, text: &str) -> Changelog {
        Changelog {
            project: "binks".into(),
            tag: tag.into(),
            prev: Some("v1".into()),
            source: "merged PRs".into(),
            range: format!("v1..{tag}"),
            text: text.into(),
            tags: ["v3", "v2", "v1"].map(String::from).to_vec(),
        }
    }

    #[test]
    fn the_pane_ends_in_the_changelog_of_the_tag_on_show_and_where_it_sits_in_the_picker() {
        let s = sample();
        let ok = Ok(changelog(
            "v2",
            "- a fix (#1)\n\n### Added\n- a long line that has to wrap at the pane width (#2)",
        ));
        let lines = pane(app(&s, "binks"), false, Some(&ok), 40);
        let at = lines.iter().position(|l| l.contains("Changelog")).unwrap();
        let head = lines[at..at + 2].join(" ");
        assert!(head.contains("v2") && head.contains("2 of 3"), "{lines:?}");
        assert!(lines.iter().any(|l| l.trim() == "- a fix (#1)"));
        assert!(lines.iter().any(|l| l.trim() == "### Added"));
        assert!(lines.iter().any(|l| l.contains("(#2)")), "{lines:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= 40), "{lines:?}");
    }

    #[test]
    fn the_pane_lists_the_releases_with_when_the_one_before_and_where_each_reached() {
        use hub_core::release_graph::Shipment;
        let s = sample();
        let mut a = app(&s, "binks").clone();
        assert!(pane(&a, false, None, 80)
            .iter()
            .any(|l| l.contains("Releases") && l.contains("no tags read")));
        a.line = "build".into();
        a.history = (0..10)
            .map(|i| Shipment {
                tag: format!("v0.5.0-binks{}", 10 - i),
                at_text: "11-10".into(),
                prev: (i < 9).then(|| format!("v0.5.0-binks{}", 9 - i)),
                prev_text: if i < 9 {
                    format!("v0.5.0-binks{}", 9 - i)
                } else {
                    "first tag".into()
                },
                reached_text: if i == 0 {
                    "binks-steam-beta 11-10".into()
                } else {
                    "not recorded".into()
                },
                ..Default::default()
            })
            .collect();
        let lines = pane(&a, false, None, 80);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("10 build tags (no release tag yet)")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains(
                "v0.5.0-binks10  11-10  prev v0.5.0-binks9  reached binks-steam-beta 11-10"
            )),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l.contains("and 2 older")), "{lines:?}");
        let at = |k: &str| lines.iter().position(|l| l.contains(k)).unwrap();
        assert!(
            at("Releases") < at("Changelog"),
            "the history sits above the changelog"
        );
    }

    #[test]
    fn the_pane_lists_the_apps_build_runs_newest_first_and_counts_the_one_running() {
        use hub_core::releases::AppBuild;
        let s = sample();
        let mut a = app(&s, "binks").clone();
        assert!(pane(&a, false, None, 100)
            .iter()
            .any(|l| l.contains("Builds") && l.contains("no build run joined")));
        let b = |tag: &str, state: &str, live: bool| AppBuild {
            tag: tag.into(),
            workflow: "Release builds".into(),
            state_text: state.into(),
            live,
            started_text: "11-11 00:16".into(),
            ended_text: if live { "-" } else { "11-11 02:33" }.into(),
            ..Default::default()
        };
        a.builds = vec![b("v0.5.0-binks8", "in progress 4m", true)];
        a.builds
            .extend((0..7).map(|i| b(&format!("v0.5.0-binks{}", 7 - i), "success", false)));
        let lines = pane(&a, false, None, 100);
        assert!(
            lines.iter().any(|l| l.contains("8 runs, 1 in progress")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l
                    .contains("v0.5.0-binks7  Release builds  success  11-11 00:16 - 11-11 02:33")),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l.contains("and 2 older")), "{lines:?}");
        let at = |k: &str| lines.iter().position(|l| l.contains(k)).unwrap();
        assert!(at("v0.5.0-binks8") < at("v0.5.0-binks7"), "newest first");
        assert!(at("8 runs") < at("Changelog"));
    }

    #[test]
    fn a_changelog_still_being_read_or_refused_or_empty_says_so() {
        let s = sample();
        let a = app(&s, "binks");
        assert!(pane(a, false, None, 80)
            .iter()
            .any(|l| l.contains("Changelog") && l.contains("reading...")));
        let err = Err("release-state: binks has no release tags".to_string());
        assert!(pane(a, false, Some(&err), 100)
            .iter()
            .any(|l| l.contains("binks has no release tags")));
        let none = Ok(changelog("v2", ""));
        assert!(pane(a, false, Some(&none), 80)
            .iter()
            .any(|l| l.trim() == "no merged PRs in v1..v2"));
    }

    #[test]
    fn the_picker_walks_older_and_newer_and_stops_at_the_ends() {
        let mut v = ReleasesView::default();
        assert_eq!(v.pick(1), None, "nothing read, nothing to pick");
        v.cl.read = Some(Ok(changelog("v2", "")));
        assert_eq!(v.pick(1).as_deref(), Some("v1"));
        assert_eq!(v.pick(-1).as_deref(), Some("v3"));
        v.cl.read = Some(Ok(changelog("v1", "")));
        assert_eq!(v.pick(1), None);
        v.cl.read = Some(Err("gone".into()));
        assert_eq!(v.pick(1), None);
    }

    #[test]
    fn the_pane_lists_the_history_and_its_runs_and_says_a_failed_read() {
        use hub_core::releases::{Deploy, Deploys};
        let mut s = sample();
        let d = |version: &str, state: &str| Deploy {
            version: version.into(),
            state: state.into(),
            at: AT,
            url: Some("https://github.test/run/7".into()),
            ..Default::default()
        };
        let at = s.apps.iter().position(|a| a.project == "binks").unwrap();
        s.apps[at].channels[0].deploys = Deploys {
            source: "o/r".into(),
            prev: Some("v1".into()),
            history: vec![d("v3", "fail"), d("v2", "ok")],
            ..Default::default()
        };
        let p = Palette::default();
        let lines = pane(&s.apps[at], false, None, 200);
        assert!(
            lines.iter().any(|l| l.contains("Prev") && l.contains("v1")),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l.contains("v2 ok")), "{lines:?}");
        let failed = detail(&s.apps[at], false, p, AT, 200, None, None)
            .into_iter()
            .find(|l| text(l).contains("v3 fail"))
            .unwrap();
        assert!(
            text(&failed).contains("https://github.test/run/7"),
            "{}",
            text(&failed)
        );
        s.apps[at].channels[0].deploys = Deploys {
            source: "o/r".into(),
            error: Some("gh api failed".into()),
            ..Default::default()
        };
        let lines = pane(&s.apps[at], false, None, 200);
        assert!(
            lines.iter().any(|l| l.contains("gh api failed (o/r)")),
            "{lines:?}"
        );
    }
}
