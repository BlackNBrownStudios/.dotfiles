//! The Releases page: every app from `hub_core::releases::read` on the shared data table
//! (`datatable`: `/` query, `f` state, `s`/`S` sort, `x` clear), one row each with what is live
//! where it matters most. The opened app's pane lists its headline env's channels, its other envs
//! under a fold (`F`), then its changelog. The page is the layout's inner tabs (Apps and Release
//! runs, `hub_core::layout`), switched with Left/Right.

use agent_core::fmt::{age, counted, dur_secs};
use hub_core::app_status::AppStatus;
use hub_core::builds::Builds;
use hub_core::lanes::Flow;
use hub_core::layout;
use hub_core::links::{Kind, Link};
use hub_core::releases::{App, Changelog, Deploy, Level, Release, Releases, STALE_SECS};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{clock, Palette};
use crate::innertabs;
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

/// The Apps page's last line: Release runs as a linked count to Infra's Runs under `release:*`
/// (`hub_core::builds::Builds::release_line`). Before the first ledger read lands it says it is
/// reading; a read that failed is the line's own `not read`, never zero.
pub fn footer(b: Option<&Builds>, p: Palette) -> Line<'static> {
    let Some(b) = b else {
        return Line::styled("Release runs: reading...", p.dim());
    };
    let line = b.release_line();
    let to = line.link.tab_args().map_or(String::new(), |(t, a)| {
        format!("  (hub --tab {t} --q '{a}')")
    });
    Line::from(vec![
        Span::styled(line.says().to_string(), level(line.level, p)),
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
        let mut head = vec![Span::styled(s.summary.text().to_string(), p.head())];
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
        let mut out = vec![
            Line::styled(s.question.full().to_string(), p.head()),
            Line::from(head),
        ];
        if !s.gaps.is_empty() {
            out.push(Line::styled(s.gaps.full().to_string(), p.warn()));
        }
        out.push(Line::from(spans));
        if !s.coverage.is_empty() {
            out.push(Line::styled(
                format!("coverage: {}", s.coverage.full()),
                p.dim(),
            ));
        }
        out.extend(crate::fmt::unread(&s.errors, p));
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
        cell(a.channels_text.full().to_string(), p.warn())
    } else {
        a.channels_text.full().to_string().into()
    };
    vec![
        a.project.clone().into(),
        if a.stage.is_empty() {
            cell("-".to_string(), p.dim())
        } else {
            tinted(&a.stage, a.stage_level)
        },
        a.live_text.full().to_string().into(),
        cell(a.status_text.full().to_string(), level(a.level, p)),
        // `no check` is the blank; `not read` is a failed read and keeps its amber.
        if a.checks.says == "no check" {
            cell(a.checks.says.text(), p.dim())
        } else {
            tinted(a.checks.says.text(), a.checks.level)
        },
        channels,
        cell(a.released_text.full().to_string(), p.dim()),
        tinted(a.last_deploy_text.full(), a.deploy_level),
    ]
}

/// One side's pane line: the value, where it was read from, then its image or what failed.
fn side(s: &hub_core::releases::Side, text: &str) -> String {
    let mut out = format!("{text} from {}", s.source);
    if let Some(i) = &s.image {
        out += &format!(", image {i}");
    }
    if let Some(e) = &s.error {
        out += &format!(": {}", e.full());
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
    let mut status = r.status_text.full().to_string();
    if let Some(t) = r.drift_since {
        status += &format!(" since {}", clock(t, now));
    }
    if let Some(t) = r.probed_at {
        status += &format!(", probed {}", clock(t, now));
    }
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::styled(format!("  {}  ", r.label.full()), p.head()),
            Span::styled(status, level(r.level, p)),
        ]),
        w,
    )];
    let mut part = |label: &str, text: &str, style: Style| {
        out.extend(wrapped(&format!("    {label:<LABEL$} "), text, style, p, w));
    };
    let plain = Style::default();
    part("Pinned", &side(&r.pinned, r.pinned_text.full()), plain);
    part("Live", &side(&r.live, r.live_text.full()), plain);
    if let Some(t) = &r.tag {
        part("Tag", t, plain);
    }
    if let Some(e) = &r.deploys.error {
        part(
            "Deploys",
            &format!("{} ({})", e.full(), r.deploys.source),
            p.warn(),
        );
    }
    if let Some(v) = &r.deploys.prev {
        part("Prev", v, plain);
    }
    for d in &r.deploys.history {
        let style = if d.failed() { p.warn() } else { plain };
        part("Deploy", &deploy_line(d, now), style);
    }
    if let Some(t) = &r.location {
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
        part("Deps", r.deps_text.full(), plain);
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

/// One shipment of the app's history: its tag, when, the tag before, where it reached, its PRs and rows.
fn history_line(h: &hub_core::release_graph::Shipment) -> String {
    format!(
        "    {}  {}  prev {}  reached {}  prs {}  rows {}",
        h.tag,
        h.at_text.full(),
        h.prev_text.full(),
        h.reached_text.full(),
        h.prs_text.full(),
        h.rows_text.full()
    )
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
    let says = if hub_core::releases::blank(a.live_text.full()) {
        a.status_text.full().to_string()
    } else {
        format!("{}, {}", a.live_text.full(), a.status_text.full())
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
            Line::styled(format!("  channels {}", a.channels_text.full()), p.dim()),
            w,
        ),
        clip_line(
            Line::styled(
                format!("  stage {}", a.stage_text.full()),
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
            Line::styled(format!("  coverage {}", a.coverage_text.full()), p.dim()),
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
            Span::styled(format!("  {}", a.others_text.full()), p.dim()),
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
        let kind = match a.tag_line.as_str() {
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
            let style = if h.reached.is_empty() { p.dim() } else { plain };
            out.push(clip_line(Line::styled(history_line(h), style), w));
        }
        if a.history.len() > HISTORY_LINES {
            let more = a.history.len() - HISTORY_LINES;
            out.push(Line::styled(
                format!("    and {more} older; [ ] walks them in the changelog"),
                p.dim(),
            ));
        }
    }
    out.extend(build_lines(a, p, w));
    out.extend(changelog_lines(cl, p, w));
    out.extend(app_flags_line(a, p, w));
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

/// The build runs joined to its tags, newest first, as the web's Builds table says them.
fn build_lines(a: &App, p: Palette, w: usize) -> Vec<Line<'static>> {
    let live = a.builds.iter().filter(|b| b.live).count();
    let head = format!("  {:<LABEL$} ", "Builds");
    let mut out = wrapped(&head, &builds_line(a.builds.len(), live), p.dim(), p, w);
    for b in a.builds.iter().take(BUILD_LINES) {
        let line = format!(
            "    {}  {}  {}  {} - {}",
            b.tag,
            b.workflow,
            b.state_text.full(),
            b.started_text.full(),
            b.ended_text.full()
        );
        out.push(clip_line(Line::styled(line, level(b.level, p)), w));
    }
    if a.builds.len() > BUILD_LINES {
        let more = a.builds.len() - BUILD_LINES;
        out.push(Line::styled(format!("    and {more} older"), p.dim()));
    }
    out
}

/// Where the app's flags are: its agent-web page, since only agent-web reads Forgejo and the
/// cluster for them (`flags_lines`).
fn app_flags_line(a: &App, p: Palette, w: usize) -> Vec<Line<'static>> {
    let to = Link::to(Kind::App, a.project.clone()).href();
    let text = format!("in agent-web only: Releases > Apps > {} ({to})", a.project);
    wrapped(&format!("  {:<LABEL$} ", "Flags"), &text, p.dim(), p, w)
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
        let ups: Vec<String> = c.uptime.iter().map(|(k, v)| format!("{k} {v}")).collect();
        out.push(clip_line(
            Line::from(vec![
                Span::styled(format!("    {}  ", c.check_name), Style::default()),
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
            Line::styled(format!("    {}  {}", i.check_name, i.text.full()), style),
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

/// Releases > Flags: a pointer, because the flags are Forgejo's and the cluster's reads, which only
/// agent-web makes (`hub_core::app_flags`); it was Settings' Apps until 2026-12-02.
pub fn flags_lines(p: Palette, w: usize) -> Vec<Line<'static>> {
    vec![clip_line(
        Line::styled(
            "Flags (each app's Forgejo repo and cluster deploy) are drawn in agent-web's Releases only.",
            p.dim(),
        ),
        w,
    )]
}

/// The Flags page as the TUI draws it: the strip, then the pointer.
pub fn flags_page(strip: Line<'static>, p: Palette, w: usize) -> Vec<Line<'static>> {
    std::iter::once(strip).chain(flags_lines(p, w)).collect()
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

/// Releases > Timeline as text (`hub_core::lanes`): the project, window and key, then the CI lanes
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
    let warn =
        |s: &hub_core::display::Shown| clip_line(Line::styled(s.full().to_string(), p.warn()), w);
    let clipped = (!f.clipped.is_empty()).then_some(&f.clipped);
    out.extend(clipped.into_iter().chain(&f.errors).map(warn));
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
mod tests;
