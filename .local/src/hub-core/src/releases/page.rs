//! The Releases pages described once (`view`). The Apps page: the tab's question, the snapshot's
//! summary and age, the channels it could not read, the apps table, how full each history column
//! is and the Release runs count, in the `table` section. A release's page (`release`) and a
//! version's page (`version`): the pipeline of a cut, the cuts, the rows and the apps of a version.
//! An opened app's page (`app`): its stage, channels, history and builds, and its status (`status`):
//! its Gatus checks with their uptime, days and latency, and its incidents. hub-tui draws them with
//! `pagedraw.rs`, agent-web with `page.js`. Timeline (`flow`) and Flags (`flags`) are described in
//! their own files.

use std::collections::HashMap;

use agent_core::fmt::age;
use chrono::{Local, TimeZone};

use super::{blank, build, App, AppBuild, Release, Releases, Side, STALE_SECS};
use crate::app_status::{AppStatus, Check, Day, Incident};
use crate::count_line::CountLine;
use crate::display::Shown;
use crate::layout::page_rows;
use crate::release_graph::Shipment;
use crate::release_page::{self, Action, Cut};
use crate::table::{self, Keys, Summary, View};
use crate::version_page::{self, AppRelease};
use crate::view::{
    clock, Bar, Cell, Chart, Col, Fold, Go, Head, How, Kind, Part, Row, Run, Section, Seg, Table,
    Tile, Tone, Unit,
};

/// The tab's tables past the Apps one, each with the prefix its view keys carry in the page's URL
/// (static/releases.js `REL_TABLES`, assets.rs checks it): `rc` reads `rcq`, `rcs`, `rcsort`,
/// `rcdir` and `rcpg`.
pub const TABLES: [(&str, &str); 8] = [
    ("channels", "rc"),
    ("history", "rh"),
    ("builds", "rb"),
    ("incidents", "ri"),
    ("flags", "rf"),
    ("cuts", "rk"),
    ("rows", "rv"),
    ("apps", "ra"),
];

/// Table `name`'s prefix (`TABLES`).
pub fn pre(name: &str) -> &'static str {
    TABLES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| *p)
        .expect("a releases table is one of TABLES")
}

/// Table `name`'s rows under the view its prefixed keys in `q` ask for, at its page of
/// `page_rows("releases/<name>")`, or every row where `q` holds [`EVERY`]. The terminal's app page
/// passes an empty `q`: the first page, unfiltered.
pub fn cut<'r, R: table::Row>(
    rows: &'r [R],
    q: &HashMap<String, String>,
    name: &str,
) -> (Vec<&'r R>, Summary) {
    let per = if q.contains_key(EVERY) {
        usize::MAX
    } else {
        page_rows(&format!("releases/{name}"))
    };
    Keys::of(q, pre(name)).shown_page(rows, per)
}

/// The key that asks for a table whole: the terminal's version and release pages have no pager.
pub const EVERY: &str = "every";

/// The search box's hint.
pub const HINT: &str = "search, or stage:alpha channel:prod status:drift";
/// What a row's click names: the app whose page opens (`links::Kind::App`).
pub const OPEN: &str = "app";

/// How the page is viewed: the apps table's view, the Release runs count (None until the builds
/// read has answered), and now.
#[derive(Debug, Default, Clone)]
pub struct Opts<'a> {
    pub apps: View,
    pub runs: Option<&'a CountLine>,
    pub now: i64,
}

/// `App::COLUMNS` less `channel` and `id`, which filter without a column (the app's page says
/// them). Narrow, LAST DEPLOY (blank until a recorder writes) goes first, then RELEASED.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("project", "app", false, 0).grows(16, 26),
        // `draft`, `alpha`: the ladder's longest word.
        Col::new("stage", "stage", false, 4).capped(5),
        Col::new("live", "deployed", false, 3).grows(16, 28),
        Col::new("status", "status", false, 1).capped(10),
        // `Partial outage: chat`; more names clip, the app's page lists them.
        Col::new("checks", "checks", false, 2).capped(22),
        // `2 not read, 4 ok, 1 released`.
        Col::new("channels", "channels", false, 5).capped(28),
        // `v1.19.0 10-27 15:02`; a longer build tag clips.
        Col::new("released", "released", false, 6).capped(24),
        // `10-26 15:02 fail`.
        Col::new("last_deploy", "last deploy", false, 7).capped(16),
    ]
}

/// The Apps page: one `table` section.
pub fn page(s: &Releases, o: &Opts) -> Vec<Section> {
    let (rows, summary) = o.apps.summary(&s.apps);
    let stale = s.stale(o.now);
    let head = Head {
        name: Shown::title("Apps"),
        count: Some(summary.count()),
        tone: Tone::warn_if(stale || !s.gaps.is_empty(), Tone::Plain),
        says: Some(s.question.clone()).filter(|q| !q.is_empty()),
        fold: None,
    };
    let empty = if s.apps.is_empty() {
        "No apps."
    } else {
        "No app matches."
    };
    let mut parts = lead(s, o.now, stale);
    parts.push(build::form(build_tags(s)));
    parts.push(Part::table(Table {
        pre: "",
        id: "rel",
        hint: HINT,
        head: None,
        view: Some(summary),
        cols: cols(),
        rows: rows.iter().map(|a| row(a)).collect(),
        empty: Some(Shown::note_kept(empty)),
        more: None,
    }));
    parts.extend(foot(s, o.runs));
    vec![Section {
        id: "table",
        head: Some(head),
        parts,
    }]
}

/// The newest build tags of each app (`build::TAGS_PER_APP`), newest app first, each once: the
/// tags the Queue build form offers to resend.
fn build_tags(s: &Releases) -> Vec<String> {
    let mut tags: Vec<String> = vec![];
    for h in s
        .apps
        .iter()
        .flat_map(|a| a.history.iter().take(build::TAGS_PER_APP))
    {
        if !tags.contains(&h.tag) {
            tags.push(h.tag.clone());
        }
    }
    tags
}

/// What sits over the table: the apps and each status's count as tiles, the snapshot's age, the
/// stale line, what could not be read.
fn lead(s: &Releases, now: i64, stale: bool) -> Vec<Part> {
    let apps = if s.at > 0 || !s.apps.is_empty() {
        s.apps.len().to_string()
    } else {
        "-".into()
    };
    let mut tiles = vec![Tile::figure("apps", &apps, Tone::Plain)];
    tiles.extend(
        super::tally(s.apps.iter().map(|a| a.status.as_str()))
            .into_iter()
            .map(|(word, n, l)| Tile::figure(word, &n.to_string(), Tone::verdict(l))),
    );
    let mut parts = vec![Part::Tiles { tiles }];
    if s.at > 0 {
        parts.push(Part::line(
            &format!("refreshed {} ({} ago)", clock(s.at, now), age(now - s.at)),
            Tone::Plain,
        ));
    }
    if stale {
        parts.push(Part::Tiles {
            tiles: vec![
                Tile::figure("Release snapshot", "Stale", Tone::Warn).noted(&format!(
                    "Snapshot taken {} ago, older than the collector's cadence ({}).",
                    age(now - s.at),
                    age(STALE_SECS)
                )),
            ],
        });
    }
    parts.extend(
        [s.gaps.full()]
            .into_iter()
            .filter(|text| !text.is_empty())
            .map(|text| Part::Tiles {
                tiles: vec![Tile::figure("Release coverage", "Incomplete", Tone::Warn).noted(text)],
            })
            .collect::<Vec<_>>(),
    );
    for e in &s.errors {
        parts.push(Part::Tiles {
            tiles: vec![
                Tile::figure("Release sources", crate::reading::NOT_READ, Tone::Warn)
                    .noted(&format!("unread: {}", e.full())),
            ],
        });
    }
    parts
}

/// What sits under the table: how full each history column is, then the Release runs count. The
/// runs live on Infra's Runs under `release:*`; the page ends in their linked tile.
fn foot(s: &Releases, runs: Option<&CountLine>) -> Vec<Part> {
    let mut parts = vec![];
    if !s.coverage.is_empty() {
        parts.push(Part::Fold {
            fold: Fold::web("rel-coverage"),
            name: Shown::title("Coverage"),
            parts: vec![Part::line(s.coverage.full(), Tone::Plain)],
        });
    }
    parts.push(match runs {
        Some(c) => Part::Tiles {
            tiles: vec![c.tile()],
        },
        None => Part::line("Release runs: reading...", Tone::Plain),
    });
    parts
}

/// A cell whose words say the fact is absent (`BLANKS`) is dim; the rest take `tone`.
fn said(text: &str, tone: Tone) -> Cell {
    Cell::tone(text, if blank(text) { Tone::Dim } else { tone })
}

/// One app: its name links to its Projects card, a click on the rest opens its page.
fn row(a: &App) -> Row {
    let stage = if a.stage.is_empty() {
        Cell::tone("-", Tone::Dim)
    } else {
        Cell::tone(&a.stage, Tone::level(a.stage_level))
    };
    // `no check` is the blank; `not read` is a failed read and keeps its amber.
    let checks = a.checks.says.full();
    let checks = if checks == "no check" {
        Cell::tone(checks, Tone::Dim)
    } else {
        Cell::tone(checks, Tone::level(a.checks.level))
    };
    // The app's word is its verdict, drawn by the word alone so `ok` is one hue on every card: a
    // tripped watch or failed deploy says so in the cells beside it, never by recolouring it.
    let status = Tone::verdict(crate::releases::word_level(&a.status));
    Row {
        go: Some(Go {
            key: OPEN,
            pick: a.project.clone(),
            how: How::Set,
        }),
        ..Row::of(vec![
            Cell {
                href: crate::table::Row::link(a, "project").map(|l| l.href()),
                ..Cell::new(&a.project)
            },
            Cell {
                tip: Some(a.stage_text.clone()),
                ..stage
            },
            said(a.live_text.full(), Tone::Plain),
            Cell::tone(a.status_text.full(), status),
            checks,
            Cell::tone(
                a.channels_text.full(),
                Tone::warn_if(a.unread > 0, Tone::Plain),
            ),
            said(a.released_text.full(), Tone::Plain),
            said(a.last_deploy_text.full(), Tone::level(a.deploy_level)),
        ])
    }
}

/// A run's or job's state (`green`, `red`, `running`, `queued`, `other`) as its tone.
fn run_tone(state: &str) -> Tone {
    match state {
        "green" => Tone::Ok,
        "red" => Tone::Bad,
        "running" | "queued" => Tone::Warn,
        _ => Tone::Dim,
    }
}

/// `yes` when `on`, else `no`.
fn pick(on: bool, yes: Tone, no: Tone) -> Tone {
    if on {
        yes
    } else {
        no
    }
}

/// A labelled fact in `tone`, left out when it has none.
fn field(label: &'static str, text: &str, tone: Tone) -> Option<Part> {
    let runs = vec![Run::new(text, tone)];
    (!text.is_empty()).then_some(Part::Field { label, runs })
}

/// `url` when it is an https one, the only kind drawn as a link, else empty.
fn https(url: &str) -> &str {
    if url.starts_with("https:") {
        url
    } else {
        ""
    }
}

/// Words in `tone` that link to `href`, plain where it has none.
fn run_to(text: &str, href: &str, tone: Tone) -> Run {
    Run {
        href: Some(href.to_string()).filter(|h| !h.is_empty()),
        ..Run::new(text, tone)
    }
}

/// A cell that links to `href`, plain where it has none.
fn link(text: &str, href: &str) -> Cell {
    let href = Some(href.to_string()).filter(|h| !h.is_empty());
    Cell {
        href,
        ..Cell::new(text)
    }
}

/// Table `name` (`TABLES`, its id `rel-<prefix>`) in a section of its own, under its head: `rows`
/// cut to the view `q`'s keys ask for, each drawn by `row`, `empty` when it has none.
fn list<R: table::Row>(
    rows: &[R],
    q: &HashMap<String, String>,
    (name, id, says, hint, empty): (&'static str, &'static str, &str, &'static str, &str),
    cols: Vec<Col>,
    row: impl Fn(&R) -> Row,
) -> Section {
    let (kept, t) = cut(rows, q, name);
    let mut title = name.to_string();
    title[..1].make_ascii_uppercase();
    let t = Table {
        pre: pre(name),
        id,
        hint,
        head: Some(Head {
            count: Some(t.count()),
            ..Head::new(&title, Tone::Plain, Some(says))
        }),
        view: Some(t),
        cols,
        rows: kept.into_iter().map(row).collect(),
        empty: Some(Shown::note_kept(empty)),
        more: None,
    };
    Section {
        id: name,
        head: None,
        parts: vec![Part::table(t)],
    }
}

/// An opened app's page, `#releases/apps/<app>`: its word, stage and coverage, then its channels
/// (each one's sides, deploys, watches and deps under the `F` fold), its releases and its build
/// runs, each table under the view `q`'s keys ask for. Its status (`status`), changelog and flags
/// are reads of their own, drawn around these.
pub fn app(a: &App, q: &HashMap<String, String>, now: i64) -> Vec<Section> {
    let says = [a.live_text.full(), a.status_text.full()];
    let says: Vec<&str> = says.into_iter().filter(|t| !blank(t)).collect();
    let name = Shown::name(&a.project);
    // A stage that asks nothing more is muted: a green line would shout.
    let stage = match Tone::level(a.stage_level) {
        Tone::Plain => Tone::Dim,
        t => t,
    };
    let mut parts = vec![];
    parts.extend(field("Stage", a.stage_text.full(), stage));
    parts.extend(field("Coverage", a.coverage_text.full(), Tone::Dim));
    let app = Section {
        id: "app",
        head: Some(Head {
            name,
            ..Head::new("", Tone::verdict(a.level), Some(&says.join(", ")))
        }),
        parts,
    };
    vec![app, channels(a, q, now), history(a, q), builds(a, q)]
}

/// An app's channels, then each one's detail under the `F` fold.
fn channels(a: &App, q: &HashMap<String, String>, now: i64) -> Section {
    let cols = vec![
        Col::new("channel", "channel", false, 3).capped(10),
        Col::new("id", "id", false, 0).flex(16),
        Col::new("live", "deployed", false, 1).capped(18),
        Col::new("pinned", "pinned", false, 4).capped(18),
        Col::new("status", "status", false, 2).capped(10),
        Col::new("where", "where", false, 5).capped(16),
    ];
    let hint = "search, or channel:prod status:drift";
    let it = (
        "channels",
        "rel-rc",
        a.channels_text.full(),
        hint,
        "No channel pins this app.",
    );
    let mut s = list(&a.channels, q, it, cols, channel_row);
    s.parts.push(Part::Fold {
        fold: Fold::keyed("rel-channel-detail", 'F'),
        name: Shown::title("Each channel's sides, deploys and watches"),
        parts: a.channels.iter().flat_map(|r| channel(r, now)).collect(),
    });
    s
}

/// An app's tags, newest first: when, the one before, where each reached, its PRs and rows.
fn history(a: &App, q: &HashMap<String, String>) -> Section {
    let tags = match a.tag_line.as_str() {
        "build" => "build tags (no release tag yet)",
        _ => "release tags",
    };
    let cols = vec![
        Col::new("tag", "release", false, 0).grows(14, 28),
        Col::new("at", "released", false, 1).capped(12),
        Col::new("prev", "prev", false, 4).capped(14),
        Col::new("reached", "reached", false, 2).flex(12),
        Col::new("prs", "prs", false, 3).capped(16),
        Col::new("rows", "rows", false, 5).capped(16),
    ];
    let row = |h: &Shipment| {
        let fact = |t: &Shown| said(t.full(), Tone::Plain);
        Row::of(vec![
            link(&h.tag, &h.href),
            Cell::new(h.at_text.full()),
            Cell::tone(h.prev_text.full(), Tone::Dim),
            fact(&h.reached_text),
            fact(&h.prs_text),
            fact(&h.rows_text),
        ])
    };
    let it = (
        "history",
        "rel-rh",
        tags,
        "search, or reached:prod",
        "No tags read.",
    );
    list(&a.history, q, it, cols, row)
}

/// An app's build runs joined to a tag, the ones in progress counted.
fn builds(a: &App, q: &HashMap<String, String>) -> Section {
    let cols = vec![
        Col::new("tag", "tag", false, 0).grows(14, 28),
        Col::new("workflow", "workflow", false, 2).flex(12),
        Col::new("state", "state", false, 1).capped(14),
        Col::new("started", "started", false, 3).capped(12),
        Col::new("ended", "finished", false, 4).capped(12),
    ];
    let row = |b: &AppBuild| {
        Row::of(vec![
            link(&b.tag, https(&b.url)),
            Cell::new(&b.workflow),
            Cell::tone(b.state_text.full(), Tone::verdict(b.level)),
            Cell::new(b.started_text.full()),
            Cell::tone(b.ended_text.full(), pick(b.live, Tone::Dim, Tone::Plain)),
        ])
    };
    let live = a.builds.iter().filter(|b| b.live).count();
    let going = (live > 0).then(|| format!("{live} in progress"));
    let hint = "search, or workflow:build state:failed";
    let none = "No build run joined to a tag in the last 30 days.";
    let it = (
        "builds",
        "rel-rb",
        going.as_deref().unwrap_or(""),
        hint,
        none,
    );
    list(&a.builds, q, it, cols, row)
}

/// One channel of an opened app: its deployed value red while it drifts, and why an unread one
/// could not be read where its place would be.
fn channel_row(r: &Release) -> Row {
    let place = if r.unread() {
        Cell::tone(&r.why_unread(), Tone::Warn)
    } else {
        Cell::tone(r.location.as_deref().unwrap_or(""), Tone::Dim)
    };
    let drift = pick(r.status == "drift", Tone::Bad, Tone::Plain);
    Row::of(vec![
        Cell::new(&r.channel),
        Cell::new(&r.id),
        Cell::tone(r.live_text.full(), drift),
        Cell::new(r.pinned_text.full()),
        Cell::tone(r.status_text.full(), Tone::verdict(r.status_level)),
        place,
    ])
}

/// One side of a channel: its value, where it was read from, its image, build and reason, then
/// what failed in amber.
fn side(label: &'static str, s: &Side, text: &Shown) -> Option<Part> {
    let mut from = format!("{} from {}", text.full(), s.source);
    for (word, v) in [("image", &s.image), ("build", &s.build)] {
        if let Some(v) = v {
            from += &format!(", {word} {v}");
        }
    }
    if let Some(r) = &s.reason {
        from += &format!(": {}", r.full());
    }
    let mut runs = vec![Run::new(&from, Tone::Plain)];
    runs.extend(s.error.as_ref().map(|e| Run::new(e.full(), Tone::Warn)));
    Some(Part::Field { label, runs })
}

/// A channel's detail: its label and word, both sides, its tag, place and deploys, each watch and
/// its deps.
fn channel(r: &Release, now: i64) -> Vec<Part> {
    let when: Vec<String> = [
        r.drift_since.map(|t| format!("since {}", clock(t, now))),
        r.probed_at.map(|t| format!("probed {}", clock(t, now))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let tile = Tile {
        sub: (!when.is_empty())
            .then(|| Run::new(&when.join(", "), Tone::Dim))
            .into_iter()
            .collect(),
        ..Tile::figure(r.label.full(), r.status_text.full(), Tone::verdict(r.level))
    };
    let mut out = vec![Part::Tiles { tiles: vec![tile] }];
    out.extend(side("Pinned", &r.pinned, &r.pinned_text));
    out.extend(side("Live", &r.live, &r.live_text));
    for (label, v) in [
        ("Tag", &r.tag),
        ("Where", &r.location),
        ("Prev", &r.deploys.prev),
    ] {
        out.extend(field(label, v.as_deref().unwrap_or(""), Tone::Plain));
    }
    if let Some(e) = &r.deploys.error {
        let text = format!("{} ({})", e.full(), r.deploys.source);
        out.extend(field("Deploys", &text, Tone::Warn));
    }
    for d in &r.deploys.history {
        let text = format!(
            "{} {} {}",
            clock(d.at, now),
            super::short_version(&d.version),
            d.state
        );
        let mut runs = vec![Run::new(&text, Tone::warn_if(d.failed(), Tone::Plain))];
        let url = https(d.url.as_deref().unwrap_or(""));
        runs.extend((!url.is_empty()).then(|| run_to("run", url, Tone::Plain)));
        out.push(Part::Field {
            label: "Deploy",
            runs,
        });
    }
    for w in &r.telemetry {
        let since = w
            .since
            .map_or(String::new(), |t| format!(" since {}", clock(t, now)));
        let text = format!("{} {}{since}", w.watch, w.state);
        out.extend(field("Watch", &text, Tone::level(w.level)));
    }
    if !r.deps.is_empty() {
        out.extend(field("Deps", r.deps_text.full(), Tone::Plain));
    }
    out
}

/// An opened app's status (`app_status`), under its page's head: the banner its checks read as,
/// when they last reported and what is watched there, each check with its uptimes, latency, a bar
/// a day and its hourly response time, then the incidents under the view `q`'s `ri` keys ask for.
pub fn status(s: &AppStatus, q: &HashMap<String, String>, now: i64) -> Vec<Section> {
    let checked = s.newest.map_or("no result yet".into(), |t| {
        format!("checked {} ({} ago)", clock(t, now), age(now - t))
    });
    let mut said = vec![Run::new(&checked, Tone::Dim)];
    said.extend(s.monitor.as_ref().map(|m| Run::link("Gatus", m.href())));
    let mut parts = vec![Part::Line { runs: said }];
    parts.extend(s.context.iter().map(|c| Part::Field {
        label: c.label,
        runs: vec![Run {
            text: c.text.clone(),
            tone: Tone::warn_if(c.warn, Tone::Plain),
            href: c.link.as_ref().map(|l| l.href()),
        }],
    }));
    parts.extend(field("Read", &clock(s.at, now), Tone::Dim));
    parts.extend(
        s.errors
            .iter()
            .map(Shown::full)
            .filter(|text| !text.is_empty())
            .map(|text| Part::Tiles {
                tiles: vec![
                    Tile::figure("Status sources", crate::reading::NOT_READ, Tone::Warn)
                        .noted(text),
                ],
            })
            .collect::<Vec<_>>(),
    );
    let top = Some(Head::new(
        "Status",
        Tone::verdict(s.level),
        Some(s.banner.full()),
    ));
    let status = Section {
        id: "app-status",
        head: top,
        parts,
    };
    let mut parts = vec![];
    if s.checks.is_empty() {
        let groups = s.groups.join(" or ");
        let none = format!("No check reports for {groups} yet.");
        parts.push(Part::line(&none, Tone::Plain));
    } else if !s.unchecked.is_empty() {
        let none = format!("No Gatus check yet: {}", s.unchecked.join(", "));
        parts.push(Part::line(&none, Tone::Plain));
    }
    for c in &s.checks {
        parts.extend(check(c, s.at));
    }
    let n = (!s.checks.is_empty()).then(|| s.checks.len().to_string());
    let checks = Section {
        id: "app-checks",
        head: Some(Head {
            count: n,
            ..Head::new("Checks", Tone::Plain, None)
        }),
        parts,
    };
    vec![status, checks, incidents(&s.incidents, q, now)]
}

/// The hours a check's response time chart covers, the last ending with the one before this.
const LATENCY_HOURS: i64 = 24; // mechanism: the 24h of latency app_status reads, not a choice here
/// The newest days a phone keeps of a check's day bars: 90 thin bars do not read at phone width.
const PHONE_DAYS: usize = 30; // mechanism: a layout fit to the phone's width, no operator choice

/// One Gatus check: its name, group and state, its uptimes and latency, a bar a day coloured by
/// what the day saw, and its hourly average response time (`at` is when it was read).
fn check(c: &Check, at: i64) -> Vec<Part> {
    let state = Tile {
        sub: vec![Run::new(&c.gatus_group, Tone::Dim)],
        ..Tile::figure(&c.check_name, &c.state, Tone::verdict(c.level))
    };
    let ups = c
        .uptime
        .iter()
        .map(|(w, v)| Tile::figure(&format!("up {w}"), v, Tone::Plain));
    let mut out = vec![
        Part::Tiles {
            tiles: std::iter::once(state).chain(ups).collect(),
        },
        Part::Field {
            label: "Latency",
            runs: vec![Run::new(c.latency_text.full(), Tone::Plain)],
        },
        Part::Chart(Chart {
            id: format!("rel-days-{}-{}", c.gatus_group, c.check_name),
            go: "",
            seek: None,
            name: Shown::note_kept(&format!("Last {} days", c.days.len())),
            height: 34,
            sel: String::new(),
            every: 30,
            bars: c.days.iter().map(day_bar).collect(),
            legend: vec![],
            unit: Unit::None,
            phone: PHONE_DAYS,
            numbers: None,
        }),
    ];
    out.push(if c.latency.is_empty() {
        Part::line("No response times in 24 hours.", Tone::Plain)
    } else {
        latency(
            &format!("{}-{}", c.gatus_group, c.check_name),
            &c.latency,
            at,
        )
    });
    out
}

/// A check's hourly average response time over `LATENCY_HOURS`, the last bar the hour before `at`,
/// an hour with no result a gap; `name` is the check's group and name, unique on the page.
fn latency(name: &str, points: &[(i64, f64)], at: i64) -> Part {
    let mut hours = HashMap::new();
    for &(t, ms) in points {
        hours.insert(t.div_euclid(3600) * 3600, ms);
    }
    let last = at.div_euclid(3600) * 3600 - 3600;
    let bars = (0..LATENCY_HOURS).map(|i| {
        let h = last - (LATENCY_HOURS - 1 - i) * 3600;
        let ms = hours.get(&h).copied();
        let tip = ms.map_or("no result".into(), |v| format!("average {v:.0} ms"));
        Bar {
            key: format!("h{h}"),
            bar_label: local(h, "%H:%M"),
            tip: Shown::note_kept(&format!("{}: {tip}", clock(h, at))),
            none: ms.is_none(),
            segs: vec![Seg {
                v: ms.unwrap_or(0.0),
                hue: "c1",
            }],
            tone: Tone::Plain,
        }
    });
    Part::Chart(Chart {
        id: format!("rel-latency-{name}"),
        go: "",
        seek: None,
        name: Shown::note_kept("Response time, hourly average, 24 hours"),
        height: 70,
        sel: String::new(),
        every: 6,
        bars: bars.collect(),
        legend: vec![],
        unit: Unit::Ms,
        phone: 0,
        numbers: None,
    })
}

/// A day's bar, every one the same height: no result grey, no failure green, under 1% failed
/// amber, more red; its tip the day, its uptime and what failed.
fn day_bar(d: &Day) -> Bar {
    let all = d.ok + d.fail;
    let (tone, hue) = match (all, d.fail) {
        (0, _) => (Tone::Dim, "c-other"),
        (_, 0) => (Tone::Ok, "idle"),
        (all, fail) if (fail as f64) < 0.01 * all as f64 => (Tone::Warn, "busy"),
        _ => (Tone::Bad, "wait"),
    };
    let label = local(d.at, "%b %-d");
    let failed = match d.fail {
        0 => String::new(),
        f => format!(", {f} failed of {all}"),
    };
    Bar {
        key: format!("d{}", d.at),
        tip: Shown::note_kept(&format!("{label}: {}{failed}", d.text.full())),
        bar_label: label,
        none: false,
        segs: vec![Seg { v: 1.0, hue }],
        tone,
    }
}

/// `t` in local time as `fmt` writes it: a chart's bar label, which carries no date it repeats.
fn local(t: i64, fmt: &str) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map_or(String::new(), |d| d.format(fmt).to_string())
}

/// An app's incidents of the last 7 days: the check, when it began and ended (ongoing in red) and
/// how many results failed.
fn incidents(rows: &[Incident], q: &HashMap<String, String>, now: i64) -> Section {
    let cols = vec![
        Col::new("check", "check", false, 0).flex(12),
        Col::new("from", "from", false, 1).capped(11),
        Col::new("to", "to", false, 2).capped(11),
        Col::new("fails", "failed", true, 3).capped(6),
    ];
    let row = |i: &Incident| {
        let to = match i.to {
            Some(t) => Cell::new(&clock(t, now)),
            None => Cell::tone("ongoing", Tone::Bad),
        };
        Row::of(vec![
            Cell::new(&i.check_name),
            Cell::new(&clock(i.from, now)),
            to,
            Cell::new(&i.fails.to_string()),
        ])
    };
    let it = (
        "incidents",
        "rel-ri",
        "",
        "search, or check:home",
        "No incidents in 7 days.",
    );
    list(rows, q, it, cols, row)
}

/// A release's page, `#releases/apps/<app>/<version>` (`release_page::Page`): the cut on show as
/// its pipeline, then every cut of the version, under the view `q`'s `rk` keys ask for.
pub fn release(p: &release_page::Page, q: &HashMap<String, String>) -> Vec<Section> {
    let on = p.cuts.iter().find(|c| c.tag == p.tag);
    let state = on.map_or(String::new(), |c| format!("{}, ", c.state));
    let says = format!("{state}{} tagged {}", p.tag, p.at_text.full());
    let name = Shown::name(&format!("Release {} {}", p.project, p.version));
    let head = Some(Head {
        name,
        ..Head::new(
            "",
            on.map_or(Tone::Plain, |c| Tone::verdict(c.level)),
            Some(&says),
        )
    });
    let mut links = vec![Run::link(&p.project, p.app_href.clone())];
    if !p.version_href.is_empty() {
        let up = format!("every app's cut of {}, and its rows", p.version);
        links.push(Run::link(&up, p.version_href.clone()));
    }
    let mut parts = vec![Part::Line { runs: links }];
    parts.extend(pipeline(p, None));
    let first = match p.before_version.as_str() {
        "" => String::new(),
        v => format!("the first timed against {v}"),
    };
    let release = Section {
        id: "release",
        head,
        parts,
    };
    vec![release, cuts_table(&[p], q, &first)]
}

/// A version's page, `#releases/versions/<project>/<version>` (`version_page::Page`): its cut,
/// window days and rows by state, the rows aimed at it, each app's cut, every app's cuts in one
/// table, then each app's cut on show as its pipeline, under the view `q`'s `rv`, `ra` and `rk`
/// keys ask for.
pub fn version(p: &version_page::Page, q: &HashMap<String, String>) -> Vec<Section> {
    let says = format!("{}, {}", p.status, p.cut_text.full());
    let name = Shown::name(&format!("Version {} {}", p.project, p.version));
    let head = Some(Head {
        name,
        ..Head::new(
            "",
            Tone::verdict(p.level),
            Some(says.trim_matches([',', ' '])),
        )
    });
    let mut parts = vec![];
    if !p.project_href.is_empty() {
        let runs = vec![Run::link(&p.project, p.project_href.clone())];
        parts.push(Part::Line { runs });
    }
    let b = &p.bar;
    parts.extend(field("Cut", p.cut_text.full(), Tone::Plain));
    parts.extend(field("Opened", p.opened_text.full(), Tone::Plain));
    parts.extend(field("Due", p.due_text.full(), Tone::Plain));
    parts.push(Part::Tiles {
        tiles: [
            ("done", b.done),
            ("doing", b.doing),
            ("open", b.open),
            ("dropped", b.dropped),
        ]
        .into_iter()
        .map(|(l, n)| Tile::figure(l, &n.to_string(), Tone::Plain))
        .collect(),
    });
    parts.extend(
        p.errors
            .iter()
            .map(Shown::full)
            .filter(|text| !text.is_empty())
            .map(|text| Part::Tiles {
                tiles: vec![
                    Tile::figure("Version sources", crate::reading::NOT_READ, Tone::Warn)
                        .noted(text),
                ],
            })
            .collect::<Vec<_>>(),
    );
    let version = Section {
        id: "version",
        head,
        parts,
    };
    let drawn: Vec<&release_page::Page> = p.apps.iter().filter_map(|a| a.page.as_ref()).collect();
    let mut out = vec![version, rows_table(p, q), apps_table(&p.apps, q)];
    if !drawn.is_empty() {
        out.push(cuts_table(&drawn, q, ""));
        out.push(pipelines(&p.apps));
    }
    out
}

/// Each app's cut on show as its pipeline, under the app's name and the cut's tag.
fn pipelines(apps: &[AppRelease]) -> Section {
    let mut parts = vec![];
    for a in apps {
        let Some(p) = &a.page else { continue };
        let head = Head {
            name: Shown::name(&format!("{} {}", a.app, a.tag)),
            ..Head::new("", Tone::verdict(a.level), None)
        };
        parts.extend(pipeline(p, Some(head)));
    }
    Section {
        id: "pipelines",
        head: Some(Head::new("Pipelines", Tone::Plain, None)),
        parts,
    }
}

/// A pipeline row: its stage (named on its first row), what ran, how it went, when, how long, and
/// what more it says.
fn step(stage: &str, run: Cell, state: Cell, [at, took]: [&str; 2], says: Cell) -> Row {
    let stage = Cell::tone(stage, Tone::Dim);
    Row::of(vec![
        stage,
        run,
        state,
        Cell::new(at),
        Cell::new(took),
        says,
    ])
}

/// A pipeline row that only says something.
fn note(stage: &str, says: &str) -> Row {
    let says = Cell::tone(says, Tone::Dim);
    step(stage, Cell::new(""), Cell::new(""), ["", ""], says)
}

/// One run of a stage: its workflow to its run page, its state and times, then its jobs' runner
/// waits, each job not green and why none is listed.
fn action_row(stage: &str, a: &Action) -> Row {
    let mut says = vec![a.wait_text.full().to_string()];
    let red = a.jobs.iter().filter(|j| j.state != "green");
    says.extend(red.map(|j| match j.step.as_str() {
        "" => format!("{} {}", j.job, j.state),
        step => format!("{} {} at {step}", j.job, j.state),
    }));
    let failing = says.len() > 1;
    let green = a.jobs.len() + 1 - says.len();
    if green > 0 {
        says.push(format!("{} green", agent_core::fmt::counted(green, "job")));
    }
    says.push(a.jobs_note.full().to_string());
    says.retain(|s| !s.is_empty());
    let says = Cell::tone(&says.join(", "), pick(failing, Tone::Plain, Tone::Dim));
    let state = Cell::tone(&a.state, run_tone(&a.state));
    let times = [a.started_text.full(), a.took_text.full()];
    step(stage, link(&a.workflow, &a.href), state, times, says)
}

/// The cut on show as a pipeline, one row a step, stage after stage: the cut run that made the
/// tag, the tag, the runs by what started them, then each channel and whether the cut reached it;
/// under it its PRs and rows. `head` names the cut where a page draws several.
fn pipeline(p: &release_page::Page, head: Option<Head>) -> Vec<Part> {
    let mut rows = vec![];
    let sha: String = p.sha.chars().take(9).collect();
    let tag = Cell::tone(&p.tag, Tone::Head);
    let sha = Cell::tone(&sha, Tone::Dim);
    let mut tag = Some(step("Tag", tag, Cell::new(""), [p.at_text.full(), ""], sha));
    for (i, s) in p.cut.iter().chain(&p.stages).enumerate() {
        if i == usize::from(p.cut.is_some()) {
            rows.extend(tag.take());
        }
        for (n, a) in s.actions.iter().enumerate() {
            rows.push(action_row(if n == 0 { s.label.full() } else { "" }, a));
        }
    }
    if p.stages.is_empty() {
        rows.extend(tag);
        rows.push(note("Runs", "no run of this cut in the ledger"));
    }
    let mut label = "Channels";
    if !p.channels_note.is_empty() {
        rows.push(note(label, p.channels_note.full()));
        label = "";
    }
    for c in &p.channels {
        let state = if c.reached { "reached" } else { "not yet" };
        let state = Cell::tone(state, pick(c.reached, Tone::Ok, Tone::Dim));
        let says = Cell::tone(c.text.full(), pick(c.reached, Tone::Plain, Tone::Dim));
        rows.push(step(label, Cell::new(&c.id), state, ["", ""], says));
        label = "";
    }
    let cols = vec![
        Col::new("stage", "stage", false, 3).capped(18),
        Col::new("run", "run", false, 0).grows(24, 40),
        Col::new("state", "state", false, 1).capped(11),
        Col::new("at", "at", false, 4).capped(11),
        Col::new("took", "took", true, 5).capped(8),
        Col::new("note", "says", false, 2).flex(12),
    ];
    let mut out = vec![Part::table(Table {
        head,
        cols,
        rows,
        ..Table::default()
    })];
    out.extend(field("PRs", p.prs_text.full(), Tone::Plain));
    out.extend(field("Rows", p.rows_text.full(), Tone::Plain));
    out.extend(Part::lines([p.note.full()], Tone::Plain));
    out
}

/// A time's change against the older cut, none or the same left out.
fn vs(t: &Shown) -> Option<&str> {
    Some(t.full()).filter(|v| !matches!(*v, "" | "-" | "same"))
}

/// Each workflow of a cut: its result, time, tries and change against the older cut.
fn runs_text(c: &Cut, workflows: &[String]) -> String {
    let mut runs = vec![];
    for ((state, t), wf) in c.states.iter().zip(&c.times).zip(workflows) {
        let tries = (t.attempts > 1).then(|| format!("try {}", t.attempts));
        let mut words = vec![wf, state, t.took_text.full()];
        words.extend(tries.as_deref().into_iter().chain(vs(&t.vs_text)));
        words.retain(|w| !w.is_empty());
        runs.push(words.join(" "));
    }
    runs.join(", ")
}

/// The Cuts of `pages`, one app's on a release's page and every app's (named in a first column) on
/// a version's: each cut's state, each workflow's result, time, tries and change against the
/// older cut, its wall (slower in red) and runner wait, the channels it reached and its PRs; the
/// cut on show is picked.
fn cuts_table(pages: &[&release_page::Page], q: &HashMap<String, String>, says: &str) -> Section {
    let named = pages.len() > 1;
    let cuts: Vec<Cut> = pages.iter().flat_map(|p| p.cuts.iter().cloned()).collect();
    let mut cols = vec![
        Col::new("tag", "cut", false, 0).grows(24, 40),
        Col::new("at", "tagged", false, 3).capped(11),
        Col::new("state", "state", false, 1).capped(8),
        Col::new("runs", "runs", false, 2).flex(16),
        Col::new("wall", "wall", true, 4).capped(14),
        Col::new("wait", "runner wait", true, 6).capped(11),
        Col::new("reached", "reached", false, 5).capped(20),
        Col::new("prs", "prs", false, 7).capped(16),
    ];
    if named {
        cols.insert(0, Col::new("app", "app", false, 1).capped(20));
    }
    let row = |c: &Cut| {
        let page = pages.iter().find(|p| p.project == c.app);
        let runs = runs_text(c, page.map_or(&[][..], |p| &p.workflows));
        let more = vs(&c.wall_vs_text)
            .map(|v| Run::new(v, pick(v.starts_with('+'), Tone::Bad, Tone::Dim)));
        let wall = Cell {
            more: more.into_iter().collect(),
            ..Cell::new(c.wall_text.full())
        };
        let mut cells = vec![
            link(&c.tag, &c.href),
            Cell::new(c.at_text.full()),
            Cell::tone(&c.state, Tone::verdict(c.level)),
            Cell::new(&runs),
            wall,
            Cell::new(c.wait_text.full()),
            Cell::tone(c.reached_text.full(), Tone::Dim),
            Cell::tone(c.prs_text.full(), Tone::Dim),
        ];
        if named {
            cells.insert(0, Cell::new(&c.app));
        }
        Row::of(cells).kind(if page.is_some_and(|p| p.tag == c.tag) {
            Kind::Sel
        } else {
            Kind::Plain
        })
    };
    let it = (
        "cuts",
        "rel-rk",
        says,
        "search, or state:red",
        "No cut of this version.",
    );
    list(&cuts, q, it, cols, row)
}

/// The rows aimed at a version: each to its record, who works it and its PRs.
fn rows_table(p: &version_page::Page, q: &HashMap<String, String>) -> Section {
    let cols = vec![
        Col::new("id", "row", false, 1).capped(12),
        Col::new("title", "title", false, 0).flex(20),
        Col::new("state", "state", false, 2).capped(8),
        Col::new("priority", "priority", false, 5).capped(8),
        Col::new("assignee", "assignee", false, 3).capped(20),
        Col::new("prs", "prs", false, 4).capped(24),
    ];
    let row = |r: &version_page::Row| {
        let prs: Vec<Run> = r
            .prs
            .iter()
            .map(|c| {
                run_to(
                    &format!("{} {}", c.pr_ref, c.state),
                    https(&c.url),
                    Tone::Plain,
                )
            })
            .collect();
        let prs = match prs.is_empty() {
            true => Cell::tone("-", Tone::Dim),
            false => Cell {
                more: prs,
                ..Cell::default()
            },
        };
        let who = match r.assignee.as_str() {
            "" => Cell::tone("-", Tone::Dim),
            who => {
                let more = vec![Run::new(&r.assignee_state, Tone::Dim)];
                Cell {
                    more,
                    ..link(who, &r.assignee_href)
                }
            }
        };
        Row::of(vec![
            link(&r.id, &r.href),
            Cell::new(r.title.full()),
            Cell::tone(&r.state, Tone::verdict(r.level)),
            Cell::new(&r.priority),
            who,
            prs,
        ])
    };
    let hint = "search, or state:open assignee:agent-3";
    let it = (
        "rows",
        "rel-rv",
        p.rows_note.full(),
        hint,
        "No row names this version.",
    );
    list(&p.rows, q, it, cols, row)
}

/// Each app's cut of a version, to that app's release page.
fn apps_table(apps: &[AppRelease], q: &HashMap<String, String>) -> Section {
    let cols = vec![
        Col::new("app", "app", false, 0).flex(14),
        Col::new("tag", "cut", false, 1).capped(22),
        Col::new("state", "state", false, 2).capped(10),
        Col::new("reached", "reached", false, 4).capped(20),
        Col::new("fixing", "fixing", false, 3).capped(16),
        Col::new("cuts", "cuts", true, 5),
    ];
    let row = |a: &AppRelease| {
        Row::of(vec![
            link(&a.app, &a.href),
            said(&a.tag, Tone::Plain),
            Cell::tone(&a.state, Tone::verdict(a.level)),
            said(a.reached_text.full(), Tone::Dim),
            said(&a.fixers, Tone::Plain),
            Cell::new(&a.cuts().to_string()),
        ])
    };
    let it = (
        "apps",
        "rel-ra",
        "",
        "search, or state:red",
        "No app has a cut of it.",
    );
    list(apps, q, it, cols, row)
}

mod flags;
mod flow;

pub use flags::{flags, flags_elsewhere};
pub use flow::{flow, flow_read, FlowRead};

#[cfg(test)]
mod tests;
