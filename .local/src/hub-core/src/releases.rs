//! The Releases tab, both surfaces: one row per app, what is deployed where it matters most and its
//! worst status, its channels (what is pinned and what is live on each) opened under it, from
//! `release-state show --json`, which the real runner answers in this process through fleet's
//! release_state reader (`session_actions::native`'s table) as it does the changelog. The collector owns the probes and the status words; this reader
//! adds only what a row needs to draw: the grouping, the levels, the column text and the
//! exceptions-first order. The Release runs inner tab beside the apps is `builds`' reader, cut by
//! `Scope::Release`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::builds::{self, Run};
use crate::display::{Notes, Shown};
use crate::pipeline::{dated, stamp};

use crate::layout;
use crate::links::{Kind, Link};
use crate::queue::Item;
use crate::reading::{State, NOT_READ};
use crate::release_graph::{self, Graph, Inputs, Line, Shipment};
use crate::session_actions::Runner;
use crate::table::{Row, Val};

/// A snapshot older than this is drawn amber: the collector runs every 15 minutes, and this is
/// `release-state check`'s own `--max-age` default.
pub const STALE_SECS: i64 = 3600;
/// The collector's word for a channel it could not read (`RANK` in `release-state`), which the
/// tab says as `NOT_READ` (`shown`). It is release-state's wire word, so it stays as written.
const UNREAD: &str = "unknown";
/// The collector's words, worst first (`RANK` in `release-state`). A word not listed here is
/// new, so it is drawn amber and sorts with the exceptions rather than folding as green.
const STATUSES: [(&str, Level); 6] = [
    ("drift", Level::Bad),
    (UNREAD, Level::Warn),
    ("floating", Level::Warn),
    ("ok", Level::Ok),
    ("released", Level::Ok),
    ("unreleased", Level::Ok),
];

/// What a collector word says on its own, whatever watches or deploys sit beside it: `ok` is one
/// level on every card. A word not in [`STATUSES`] is new, so amber.
pub fn word_level(status: &str) -> Level {
    STATUSES
        .iter()
        .find(|(s, _)| *s == status)
        .map_or(Level::Warn, |(_, l)| *l)
}

/// How the tab says a collector word: `unknown` is a channel the collector could not read, which
/// is what the human needs to hear. Every other word is said as it is written.
fn shown(status: &str) -> &str {
    match status {
        UNREAD => NOT_READ,
        s => s,
    }
}

/// The order an app's envs are listed in, its headline first; an env not named here follows them
/// by name.
const ENVS: [&str; 6] = ["prod", "release", "beta", "alpha", "internal", "preview"];

pub use crate::vocab::Level;

pub mod build;
pub mod page;

/// One side of a channel: the version pinned there or the version running there.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Side {
    #[serde(rename = "value")]
    pub version: Option<String>,
    /// Where the value was read from, as the probe names it; `none` when nothing is probed.
    pub source: String,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    pub image: Option<String>,
    /// A gitops pin only: when the file took this value (the commit that set it) and the value
    /// it held before.
    pub at: Option<i64>,
    pub prev: Option<String>,
    /// The store's build number: what the store reports live, or what the upload recorded on
    /// its Deployment; when both sides have one it decides the status.
    pub build: Option<String>,
    /// Why a channel moved by hand (`source` `manual`) has no recorded deploy, from the registry.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub reason: Option<Shown>,
    /// A gitops pin only: the registry's repo and the file in it, which `source` joins with the
    /// ref for display (`hub_core::app_flags` finds an app's flag files by them).
    pub repo: Option<String>,
    pub path: Option<String>,
}

/// The words a blank cell says, one per cause: nothing declares the fact, nothing recorded it,
/// it moves by hand, its read failed, the release merged nothing, or the app has no Gatus check.
/// A surface sorts and filters them as no value. docs/operations/release-state.md, "Blank cells".
pub const BLANKS: [&str; 6] = [
    "none declared",
    "not recorded",
    "manual",
    NOT_READ,
    "none merged",
    "no check",
];

/// A cell with no value: `-` or one of [`BLANKS`].
pub fn blank(cell: &str) -> bool {
    cell.is_empty() || cell == "-" || BLANKS.contains(&cell)
}

/// A version read as a whole 40-char commit hash is said as its 7-char short form, as a tag is said whole.
fn short_version(v: &str) -> String {
    let hash = v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit());
    if hash {
        crate::run_detail::short_sha(v).to_string()
    } else {
        v.to_string()
    }
}

/// Versions as one cell: each said short, comma-joined.
fn said(vs: &[String]) -> String {
    let v: Vec<String> = vs.iter().map(|v| short_version(v)).collect();
    v.join(", ")
}

impl Side {
    /// The cell: the value, `manual` for a channel moved by hand, `not recorded` for a release
    /// tag or a recorded pin nothing has made yet, `none` when this side has no source, `not
    /// read` when a read failed.
    fn text(&self, none: &str) -> String {
        match &self.version {
            Some(v) => short_version(v),
            None if self.source == "manual" => "manual".into(),
            None if self
                .error
                .as_ref()
                .is_some_and(|e| e.full() == "no release tag") =>
            {
                "not recorded".into()
            }
            None if self.source == "none" => none.into(),
            None => NOT_READ.into(),
        }
    }
}

/// One GitHub Deployment of a channel: a version, how it ended, and the run that proves it.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Deploy {
    pub version: String,
    /// `ok`, `fail`, or GitHub's word for one not finished.
    pub state: String,
    pub at: i64,
    pub url: Option<String>,
    /// The commit the Deployment was made for (its `commitOid`): the tag's commit when the
    /// recorder passes the tag as its ref, what the release graph joins on when the version
    /// names no tag.
    pub sha: Option<String>,
    /// The store's build number the upload recorded (TestFlight, Play), when it recorded one.
    pub build: Option<String>,
}

impl Deploy {
    pub fn failed(&self) -> bool {
        self.state == "fail"
    }
}

/// A channel's deployment history, from the collector.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Deploys {
    /// The GitHub repo read, `none` when the channel has none to read.
    pub source: String,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    pub history: Vec<Deploy>,
    /// The version that succeeded before the newest success.
    pub prev: Option<String>,
    /// The newest finished deployment, however it ended.
    pub last: Option<Deploy>,
}

impl Deploys {
    /// The deployments that succeeded since `midnight` (epoch seconds, local): a failed or unfinished
    /// one is no deploy. The one count the Done today card's Deploys line reads.
    pub fn today(&self, midnight: i64) -> usize {
        self.history
            .iter()
            .filter(|d| d.state == "ok" && d.at >= midnight)
            .count()
    }

    /// The PREV cell: `not read` when the read failed, else `none` when there is none.
    fn prev_text(&self, none: &str) -> String {
        match (&self.error, &self.prev) {
            (Some(_), _) => NOT_READ.into(),
            (None, Some(v)) => short_version(v),
            (None, None) => none.into(),
        }
    }

    /// The LAST DEPLOY cell: `11-06 15:00 ok`, the date dropped for one today.
    fn last_text(&self, now: i64, none: &str) -> String {
        match (&self.error, &self.last) {
            (Some(_), _) => NOT_READ.into(),
            (None, Some(d)) => format!("{} {}", stamp(d.at, now), d.state),
            (None, None) => none.into(),
        }
    }

    fn level(&self) -> Level {
        match &self.last {
            Some(d) if self.error.is_none() && d.failed() => Level::Warn,
            _ => Level::Ok,
        }
    }
}

/// One telemetry watch a channel declares.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Watch {
    pub watch: String,
    /// `OK`, `TRIP`, `pending`, `paused` or `missing`.
    pub state: String,
    pub since: Option<i64>,
    /// The manifest's `severity:` (`release-state`); a trip is red only at urgent.
    pub severity: String,
    #[serde(skip_deserializing)]
    pub level: Level,
}

impl Watch {
    /// A watch tripped at urgent is broken, any other trip needs a look (`alerts::sev_hue`), and
    /// one that was never written is a gap; `pending` has simply
    /// not run yet and `paused` was set aside on purpose, which `release-state check` does not
    /// count either; the telemetry cell names each paused one.
    fn judged(&self) -> Level {
        match self.state.as_str() {
            "TRIP" if crate::alerts::sev_hue(&self.severity) == crate::home::Level::Red => {
                Level::Bad
            }
            "TRIP" | "missing" => Level::Warn,
            _ => Level::Ok,
        }
    }
}

/// Where a status word sorts: worst first, one the reader does not know last.
pub(crate) fn rank(status: &str) -> usize {
    STATUSES
        .iter()
        .position(|(s, _)| *s == status)
        .unwrap_or(STATUSES.len())
}

/// One project channel. The `Deserialize` fields are the collector's row as it wrote it; the
/// `skip_deserializing` ones are set by [`settle`], so a surface with only the JSON can draw it.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Release {
    pub project: String,
    pub id: String,
    pub channel: String,
    #[serde(rename = "where")]
    pub location: Option<String>,
    /// A row the collector made from a project's tags, with no declared target.
    pub implicit: bool,
    pub tag: Option<String>,
    pub pinned: Side,
    pub live: Side,
    pub deploys: Deploys,
    pub status: String,
    pub drift_since: Option<i64>,
    pub telemetry: Vec<Watch>,
    pub deps: Vec<String>,
    pub probed_at: Option<i64>,
    /// The channel's provenance, the stronger of its two sides (`outside`, `flow`, `legacy`):
    /// a legacy row is grey and never needs a look, an outside one needs one.
    pub provenance: Option<String>,
    /// The worst of the status word, the watches and a failed last deploy: what orders the
    /// channel within its app.
    #[serde(skip_deserializing)]
    pub level: Level,
    /// The STATUS, TELEMETRY and LAST DEPLOY cells' own levels, for their colour.
    #[serde(skip_deserializing)]
    pub status_level: Level,
    #[serde(skip_deserializing)]
    pub watch_level: Level,
    #[serde(skip_deserializing)]
    pub deploy_level: Level,
    /// The STATUS cell: the collector's word as the tab says it (`not read` for `unknown`).
    #[serde(skip_deserializing)]
    pub status_text: Shown,
    /// The CHANNEL cell: `prod pmp-web-prod`, or `release` on an implicit row.
    #[serde(skip_deserializing)]
    pub label: Shown,
    #[serde(skip_deserializing)]
    pub pinned_text: Shown,
    #[serde(skip_deserializing)]
    pub live_text: Shown,
    #[serde(skip_deserializing)]
    pub prev_text: Shown,
    #[serde(skip_deserializing)]
    pub last_deploy_text: Shown,
    /// `2/3` watches OK, `-` with none declared.
    #[serde(skip_deserializing)]
    pub telemetry_text: Shown,
    /// Each dependency with the version pinned on it: `unity-core v0.5.0, audio`.
    #[serde(skip_deserializing)]
    pub deps_text: Shown,
}

impl Release {
    /// Why the channel has no deploy to show: moved by hand, no repo whose Deployments it
    /// reads, or nothing recorded there yet.
    fn no_deploy(&self) -> &'static str {
        if self.pinned.source == "manual" {
            "manual"
        } else if matches!(self.deploys.source.as_str(), "" | "none") {
            "none declared"
        } else {
            "not recorded"
        }
    }

    /// The version live here, else the one pinned, as the collector read it.
    fn version(&self) -> Option<String> {
        let v = self.live.version.as_ref().or(self.pinned.version.as_ref());
        v.cloned()
    }

    /// Nothing about this channel asks for attention.
    pub fn green(&self) -> bool {
        self.level.calm()
    }

    /// The collector could not read this channel: a probe or a credential failed.
    pub fn unread(&self) -> bool {
        self.status == UNREAD
    }

    /// Why the channel could not be read, as the probe said it and a page words it
    /// (`reading::failure`).
    pub fn why_unread(&self) -> String {
        self.live
            .error
            .as_ref()
            .or(self.pinned.error.as_ref())
            .map(Shown::full)
            .map_or_else(|| "no reason given".into(), crate::reading::failure)
    }

    fn word(&self) -> Level {
        word_level(&self.status)
    }

    /// What the channel says about its app: an unread one's watches and deploys, never its word.
    fn says_for_app(&self) -> Level {
        if self.unread() {
            self.watch_level.min(self.deploy_level)
        } else {
            self.level
        }
    }
}

/// Where an env sorts among an app's: [`ENVS`] first, any other after them by name.
fn env_rank(env: &str) -> (usize, &str) {
    (
        ENVS.iter().position(|e| *e == env).unwrap_or(ENVS.len()),
        env,
    )
}

/// One app: every channel of one project, what is deployed where it matters most, and the worst of
/// what the channels it could read say. A channel the collector could not read is counted, but it
/// never sets the app's word: a missing store key must not hide a prod that reads fine.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct App {
    pub project: String,
    /// The worst collector word among the channels read, `unknown` when none was.
    pub status: String,
    /// The STATUS cell: [`App::status`] as the tab says it.
    pub status_text: Shown,
    pub level: Level,
    /// The LIVE cell: `v1.19.0 prod`, the first value in env order, live before pinned.
    pub live_text: Shown,
    /// The CHANNELS cell: `7: 4 ok, 1 released, 2 not read`.
    pub channels_text: Shown,
    /// The channels the collector could not read.
    pub unread: usize,
    /// The LAST DEPLOY cell: the newest finished deployment of any channel, and its level.
    pub last_deploy_text: Shown,
    pub deploy_level: Level,
    /// The channels in env order (the headline env first), read before unread and the worst
    /// first within an env.
    pub channels: Vec<Release>,
    /// How many of [`App::channels`] are the headline env's: shown when the app opens, the rest
    /// fold under [`App::others_text`].
    pub lead: usize,
    /// The folded envs in one line: `preview 2 ok; beta 1 released; internal 1 not read`.
    pub others_text: Shown,
    /// Which tags the history reads: `release` (its own family), `build` (per-build tags, the
    /// registry's `buildTags`) or `none`.
    #[serde(rename = "line")]
    pub tag_line: String,
    /// The repo its tags are in (`owner/repo`, the line's), empty with no line: what joins a
    /// game's app to its repo's project on Releases > Timeline (`hub_core::lanes`).
    pub repo: String,
    /// Where its release line starts (the registry's `releaseFrom`, [`Line::from`]); empty when
    /// it has none, so all of its history is legacy.
    pub release_from: String,
    /// Every tag the collector kept, newest first, each joined to the channels it reached
    /// (`hub_core::release_graph`).
    pub history: Vec<Shipment>,
    /// The RELEASED cell: the newest tag and when it was made, `v1.19.0 11-10 14:02`; with
    /// none, `none declared` with no tag glob, `not read` when git failed, `not recorded` when
    /// the glob matched none. While a build runs it adds `; building <tag> (<workflow> <elapsed>)`.
    pub released_text: Shown,
    /// What the release branch holds past the newest tag, `v1.1.2 waiting to cut (3 commits)`
    /// (`release_graph::Ahead::text`), empty when nothing waits; the RELEASED cell ends with it.
    pub waiting_text: Shown,
    /// The RELEASED cell's word with no tag, kept for [`Releases::with_builds`].
    #[serde(skip)]
    pub no_release: &'static str,
    /// The build runs the release graph joins to this app's tags, newest first.
    pub builds: Vec<AppBuild>,
    /// How full each history column is ([`Coverage`]).
    pub coverage: Coverage,
    /// `prev 6/6, deployed 4/6 (1 manual, 1 not recorded), reached 2/6, rows 2/6 (4 before
    /// 2026-11-11: not recorded)`.
    pub coverage_text: Shown,
    /// The lab stage (`draft` .. `prod`), empty when the snapshot names none.
    pub stage: String,
    /// What the stage asks of the deploys: `draft: no deploy needed`,
    /// `alpha: no alpha target deployed`
    /// (`docs/stages.md`, The ladder; facts from `release-state`).
    pub stage_text: Shown,
    pub stage_level: Level,
    /// Where the stage sits on the ladder, lowest first: what the STAGE column sorts by.
    #[serde(skip)]
    pub stage_rank: Option<usize>,
    /// The CHECKS cell: its Gatus checks' banner (`hub_core::app_status::badges`), `no check`
    /// when it has none and `not read` until [`Releases::with_checks`] ran or when it failed.
    pub checks: Badge,
}

/// One build run of an app: a CI run the release graph joins to one of its tags (its run name, its
/// log's `TAG:` line, its Deployment or its tag ref), so a queued, running, failed or cancelled
/// run lists as well as one that shipped.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct AppBuild {
    pub tag: String,
    /// The workflow with its tag or run id folded out (`Release builds`, `Steam (dodginballs)`).
    pub workflow: String,
    /// `queued`, `in progress`, `success`, `failed`, `cancelled`: what the state facet matches.
    pub state: String,
    /// The state with how long a live run has gone: `queued 2m`, `in progress 14m`.
    pub state_text: Shown,
    pub level: Level,
    /// Queued or in progress.
    pub live: bool,
    /// When it started (queued: when it was created), what the table sorts `started` by.
    pub started: i64,
    pub started_text: Shown,
    /// When it finished, none while it runs; what the table sorts `ended` by.
    pub ended: Option<i64>,
    /// When it finished, with the date; `-` while it runs.
    pub ended_text: Shown,
    pub url: String,
}

/// The RELEASED cell: the newest tag with when it was made, a release line's tag as its version
/// (`v1.19.0`), a build tag as its own name; the build running now, if one is; and what waits to
/// be cut ([`App::waiting_text`]).
fn released_text(
    line: Option<&str>,
    history: &[Shipment],
    builds: &[AppBuild],
    none: &str,
    waiting: &str,
) -> Shown {
    let made = history.first().map(|h| {
        let tag = if line == Some("release") && !h.version.is_empty() {
            format!("v{}", h.version)
        } else {
            h.tag.clone()
        };
        format!("{tag} {}", h.at_text)
    });
    let building = builds.iter().find(|b| b.live).map(|b| {
        let state = b.state_text.full();
        let took = state.strip_prefix("in progress ").unwrap_or(state);
        format!("building {} ({} {took})", b.tag, b.workflow)
    });
    // A running build is the cut that ships what waited; the count is stale until the next refresh.
    let waiting = Some(waiting).filter(|w| !w.is_empty() && building.is_none());
    let text = match (made, building) {
        (Some(m), Some(b)) => format!("{m}; {b}"),
        (m, b) => m.or(b).unwrap_or_else(|| none.into()),
    };
    Shown::note(&match waiting {
        Some(w) => format!("{text}; {w}"),
        None => text,
    })
}

/// One app's checks badge from [`crate::app_status::badges`]: its banner, `no check` when no
/// Gatus group of it reported in a week, `not read` when the read failed.
pub fn check_badge(read: &Result<HashMap<String, Badge>, String>, app: &str) -> Badge {
    match read {
        Ok(m) => m
            .get(app)
            .cloned()
            .unwrap_or(Badge::new("no check", Level::Ok)),
        Err(_) => Badge::new(NOT_READ, Level::Warn),
    }
    .linked(crate::links::Kind::App, app)
}

impl Releases {
    /// Each app's CHECKS cell from [`crate::app_status::badges`]: its banner, `no check` for an
    /// app without one, and `not read` on every row (with the reason in `errors`) when the read
    /// failed. Safe to call again on a newer read.
    pub fn with_checks(&mut self, read: &Result<HashMap<String, Badge>, String>) {
        for a in &mut self.apps {
            a.checks = check_badge(read, &a.project);
        }
        if let Err(e) = read {
            self.errors.note(format!("app checks: {e}"));
        }
    }

    /// Each app with its Gatus groups, what [`crate::app_status::badges`] reads.
    pub fn check_groups(&self) -> Vec<(String, Vec<String>)> {
        self.apps
            .iter()
            .map(|a| {
                let g = crate::app_status::groups(&a.project, &a.channels);
                (a.project.clone(), g)
            })
            .collect()
    }

    /// Each app's build runs: the builds read's `runs` the release graph tied to one of its tags
    /// (the rows Release runs lists), the newest attempt of each, newest first. The RELEASED cell
    /// then says when one is running. Safe to call again on a newer read.
    pub fn with_builds(&mut self, runs: &[Run]) {
        let mut newest: HashMap<(&str, &str, u64), (&Run, &release_graph::RunRelease)> =
            HashMap::new();
        for (r, rel) in runs.iter().filter_map(|r| Some((r, r.release.as_ref()?))) {
            let e = newest.entry((&r.forge, &r.repo, r.id)).or_insert((r, rel));
            if r.attempt > e.0.attempt {
                *e = (r, rel);
            }
        }
        let mut picked: Vec<_> = newest.into_values().collect();
        picked.sort_by_key(|(r, _)| (std::cmp::Reverse(r.started), std::cmp::Reverse(r.id)));
        for a in &mut self.apps {
            a.builds = picked
                .iter()
                .filter(|(_, rel)| rel.project == a.project)
                .map(|(r, rel)| app_build(r, &rel.tag))
                .collect();
            let line = Some(a.tag_line.as_str());
            a.released_text = released_text(
                line,
                &a.history,
                &a.builds,
                a.no_release,
                a.waiting_text.full(),
            );
        }
    }
}

fn app_build(r: &Run, tag: &str) -> AppBuild {
    let took = crate::run_detail::took_text(r.took);
    let state = match (r.state.as_str(), r.result.as_deref()) {
        ("queued", _) => "queued".into(),
        ("running", _) => "in progress".into(),
        (_, Some("failure" | "startup_failure")) => "failed".into(),
        (_, Some("timed_out")) => "timed out".into(),
        (_, Some(c)) if !c.is_empty() => c.replace('_', " "),
        (s, _) => s.to_string(),
    };
    let live = matches!(r.state.as_str(), "queued" | "running");
    let state_text = if live {
        format!("{state} {took}")
    } else {
        state.clone()
    };
    let ended = (!live)
        .then(|| r.ended_at.as_deref().and_then(crate::fleet::ts))
        .flatten();
    AppBuild {
        tag: tag.to_string(),
        workflow: builds::timed_as(&r.workflow, &r.path),
        state,
        state_text: Shown::note(&state_text),
        level: r.level,
        live,
        started: r.started,
        started_text: Shown::note(&dated(r.started)),
        ended,
        ended_text: Shown::note(&ended.map_or("-".into(), dated)),
        url: r.url.clone(),
    }
}

impl App {
    /// Nothing about this app asks for attention.
    pub fn green(&self) -> bool {
        self.level.calm()
    }

    /// The project whose repo holds the app's tags, else the app's own name: whose version page
    /// (`version_page`) and whose Flow lane the app's cuts belong to.
    pub fn owner(&self) -> String {
        if self.repo.is_empty() {
            self.project.clone()
        } else {
            project_map::canonical(&self.repo)
        }
    }
}

impl Row for App {
    // `channel` and `id` are last and undrawn: they hold every channel's env and id, so
    // `channel:prod` and an id still find the app.
    const COLUMNS: &'static [&'static str] = &[
        "project",
        "stage",
        "live",
        "status",
        "checks",
        "channels",
        "released",
        "last_deploy",
        "channel",
        "id",
    ];
    const STATES: &'static [&'static str] = &["all", "attention", "ok"];
    const FACETS: &'static [&'static str] = &["project", "stage", "status"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["stage", "live", "status"];
    const STATUS: &'static str = "status";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| {
            if blank(s) {
                Val::None
            } else {
                Val::Text(s.to_string())
            }
        };
        let every = |f: fn(&Release) -> &str| {
            let mut v: Vec<&str> = self.channels.iter().map(f).collect();
            v.dedup();
            text(&v.join(" "))
        };
        match col {
            "project" => text(&self.project),
            "stage" => text(&self.stage),
            "live" => text(self.live_text.full()),
            // `not read` is a status word here, not a blank.
            "status" => Val::Text(self.status_text.full().to_string()),
            "checks" => text(self.checks.says.full()),
            "channels" => text(self.channels_text.full()),
            "released" => text(self.released_text.full()),
            "last_deploy" => text(self.last_deploy_text.full()),
            "channel" => every(|r| r.channel.as_str()),
            "id" => every(|r| r.id.as_str()),
            _ => Val::None,
        }
    }

    /// `channel:prod` matches an app with any prod channel, `status:` the app's word or the
    /// collector's (`status:unknown` as well as `status:"not read"`).
    fn vals(&self, col: &str) -> Vec<Val> {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "channel" => self.channels.iter().map(|r| text(&r.channel)).collect(),
            "id" => self.channels.iter().map(|r| text(&r.id)).collect(),
            "status" => vec![text(self.status_text.full()), text(&self.status)],
            c => vec![self.val(c)],
        }
    }

    /// A bare word searches every channel too: its versions, word, deps, place and watches,
    /// so a dep or a version an opened app would show still finds it.
    fn text(&self) -> String {
        let mut parts = vec![
            self.project.as_str(),
            self.live_text.full(),
            self.status_text.full(),
            self.checks.says.full(),
            self.channels_text.full(),
            self.released_text.full(),
            self.last_deploy_text.full(),
        ];
        for r in &self.channels {
            parts.extend([
                r.channel.as_str(),
                r.id.as_str(),
                r.pinned_text.full(),
                r.live_text.full(),
                r.status.as_str(),
                r.status_text.full(),
                r.deps_text.full(),
                r.location.as_deref().unwrap_or(""),
            ]);
            parts.extend(r.telemetry.iter().map(|t| t.watch.as_str()));
        }
        parts.join("\n").to_lowercase()
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "attention" => !self.green(),
            "ok" => self.green(),
            _ => true,
        }
    }

    /// `status` sorts worst first on the first click, not by the word's spelling.
    fn rank(&self, col: &str) -> Val {
        match col {
            "status" => Val::Num(-(rank(&self.status) as f64)),
            // Up the ladder (draft, dev, alpha, beta, prod), not by the word's spelling.
            "stage" => self.stage_rank.map_or(Val::None, |r| Val::Num(r as f64)),
            // Newest release first on the first click, by when, not by the tag's spelling.
            "released" => self
                .history
                .first()
                .and_then(|h| h.at)
                .map_or(Val::None, |a| Val::Num(a as f64)),
            _ => self.val(col),
        }
    }

    /// The app's name leads to its project page; the row itself opens the app's own page.
    fn link(&self, col: &str) -> Option<Link> {
        (col == "project").then(|| Link::to(Kind::Project, &self.project))
    }
}

/// How many of an app's history cells hold a value, per column: what the Apps summary and an
/// opened app count so a blank is a number, not a guess.
#[derive(Serialize, Debug, Default, Clone, Copy, PartialEq)]
pub struct Coverage {
    pub tags: usize,
    /// Tags with the release before them (the line's first counts: it has none to name).
    pub prev: usize,
    /// Declared channels, and those with a recorded deploy.
    pub channels: usize,
    pub deployed: usize,
    /// Tags some channel says it reached.
    pub reached: usize,
    /// Tags that merged PRs, those whose PRs name a board row, and those with none from before
    /// the links were held (`Links::since`).
    pub merged: usize,
    pub rows: usize,
    pub before: usize,
}

impl Coverage {
    fn of(channels: &[Release], history: &[Shipment], since: i64) -> Coverage {
        let declared: Vec<&Release> = channels.iter().filter(|r| !r.implicit).collect();
        let merged: Vec<&Shipment> = history.iter().filter(|h| !h.prs.is_empty()).collect();
        Coverage {
            tags: history.len(),
            prev: history
                .iter()
                .enumerate()
                .filter(|(i, h)| h.prev.is_some() || *i + 1 == history.len())
                .count(),
            channels: declared.len(),
            deployed: declared.iter().filter(|r| r.deploys.last.is_some()).count(),
            reached: history.iter().filter(|h| !h.reached.is_empty()).count(),
            merged: merged.len(),
            rows: merged.iter().filter(|h| !h.row_ids.is_empty()).count(),
            before: merged
                .iter()
                .filter(|h| h.row_ids.is_empty() && h.at.is_some_and(|a| a < since))
                .count(),
        }
    }

    fn add(&mut self, o: &Coverage) {
        self.tags += o.tags;
        self.prev += o.prev;
        self.channels += o.channels;
        self.deployed += o.deployed;
        self.reached += o.reached;
        self.merged += o.merged;
        self.rows += o.rows;
        self.before += o.before;
    }

    /// `prev 6/6, deployed 4/6, reached 2/6, rows 2/6 (4 before 2026-11-11: not recorded)`;
    /// `undeployed` follows the deployed count. Empty when there is nothing to count.
    fn text(&self, since: i64, undeployed: &str) -> String {
        let mut parts = vec![];
        if self.tags > 0 {
            parts.push(format!("prev {}/{}", self.prev, self.tags));
        }
        if self.channels > 0 {
            parts.push(format!(
                "deployed {}/{}{undeployed}",
                self.deployed, self.channels
            ));
        }
        if self.tags > 0 {
            parts.push(format!("reached {}/{}", self.reached, self.tags));
        }
        if self.merged > 0 {
            let before = if self.before > 0 {
                format!(
                    " ({} before {}: not recorded)",
                    self.before,
                    release_graph::since_day(since)
                )
            } else {
                String::new()
            };
            parts.push(format!("rows {}/{}{before}", self.rows, self.merged));
        }
        parts.join(", ")
    }
}

/// The tab's one read. `at` is 0 when there is no snapshot, and `errors` says why.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Releases {
    pub at: i64,
    /// The tab's question, from `hub_core::layout`.
    pub question: Shown,
    /// `17 apps: 1 floating, 8 ok, 4 released, 4 unreleased`.
    pub summary: Shown,
    /// `9 channels not read: steam GetAppBetas failed (6), ...`; empty when every one was read.
    pub gaps: Shown,
    /// Every app's [`Coverage`] summed: `coverage: prev 40/40, deployed 20/30, ...`.
    pub coverage: Shown,
    /// Every app, exceptions first: the tab's rows.
    pub apps: Vec<App>,
    /// Every channel, flat, for the readers that join one (the briefing).
    pub rows: Vec<Release>,
    /// The release runs of the last 30 days as a linked count to Infra's Runs under `release:*`,
    /// where they have their one full home; None until the builds read ([`Releases::with_builds`]
    /// or the surface's own `Builds::release_line`) has been asked for.
    pub release_runs: Option<crate::count_line::CountLine>,
    /// Each lab project's versions but the open one, each with its provenance mark: what a
    /// project's Releases tab lists (`project_releases`).
    #[serde(skip)]
    pub versions: HashMap<String, release_graph::Versions>,
    pub errors: Vec<Shown>,
}

impl Releases {
    /// The deploys since `midnight` per app, over its channels, busiest first (the name breaks a
    /// tie); an app with none is left out.
    pub fn deploys_today(&self, midnight: i64) -> Vec<(String, usize)> {
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for a in &self.apps {
            let n: usize = a.channels.iter().map(|c| c.deploys.today(midnight)).sum();
            *by.entry(a.project.clone()).or_default() += n;
        }
        let mut out: Vec<(String, usize)> = by.into_iter().filter(|(_, n)| *n > 0).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// An app's word is bad (a drift, a tripped watch) or the snapshot could not be read: the
    /// Apps inner tab's count (`layout::inner_count`), so it shows while another one is open.
    pub fn needs_look(&self) -> bool {
        !self.errors.is_empty() || self.apps.iter().any(|a| a.level == Level::Bad)
    }

    /// The snapshot's age against the collector's cadence: `Stale` past `STALE_SECS`, `Never`
    /// with no snapshot (that is an error in `errors`, not a stale one).
    pub fn state(&self, now: i64) -> State {
        State::of_age((self.at > 0).then_some(self.at), now, STALE_SECS)
    }

    /// The snapshot is older than the collector's cadence can explain.
    pub fn stale(&self, now: i64) -> bool {
        matches!(self.state(now), State::Stale(_))
    }
}

/// `release-state show --json`: the collector's raw facts, before any join.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Snapshot {
    pub generated_epoch: i64,
    pub rows: Vec<Release>,
    /// Each project's tag history, keyed by project (`release-state refresh`).
    pub releases: HashMap<String, Line>,
    /// What each lab project's stage asks of its deploys, keyed by project.
    stages: HashMap<String, StageFacts>,
    /// Why `stages` is empty: `notes` could not say.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub stages_error: Option<Shown>,
    /// The stage ladder, lowest first (`notes projects --stages`).
    pub ladder: Vec<String>,
    /// The raw facts `hub releases check` holds the links to.
    pub links: crate::release_graph::Links,
}

/// One project's stage against its deploys, as `release-state refresh` computed it: the rungs its
/// live targets serve and the rungs its stage needs and nothing serves. A target above the stage is
/// fine: a deploy is not the app being live.
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default)]
struct StageFacts {
    /// None when the lab sheet names no stage on the ladder.
    stage: Option<String>,
    needs: Vec<String>,
}

/// The stage cell and its level. A project with no stage on its lab sheet says so; one the
/// snapshot has no facts for (the read failed, which `errors` names) says `not read`.
fn staged(f: Option<&StageFacts>) -> (String, String, Level) {
    let Some(f) = f else {
        return (String::new(), NOT_READ.into(), Level::Warn);
    };
    let Some(stage) = f.stage.as_deref() else {
        return (String::new(), "none on the lab sheet".into(), Level::Ok);
    };
    let (text, level) = match (f.needs.is_empty(), stage) {
        (true, "draft" | "dev") => ("no deploy needed".to_string(), Level::Ok),
        (true, _) => ("deploys match".to_string(), Level::Ok),
        (false, _) => (
            format!("no {} target deployed", f.needs.join(" or ")),
            Level::Warn,
        ),
    };
    (stage.to_string(), format!("{stage}: {text}"), level)
}

/// The rows this reader was handed, joined and ordered: exceptions first, the worst on top.
fn settle(mut rows: Vec<Release>) -> Vec<Release> {
    let now = chrono::Local::now().timestamp();
    let deps: Vec<String> = rows
        .iter()
        .map(|r| release_graph::deps_text(&r.deps, &rows))
        .collect();
    for (r, deps_text) in rows.iter_mut().zip(deps) {
        r.deps_text = Shown::note(&deps_text);
        for w in &mut r.telemetry {
            w.level = w.judged();
        }
        r.status_level = r.word();
        r.status_text = Shown::chip(shown(&r.status));
        r.watch_level = r
            .telemetry
            .iter()
            .map(|w| w.level)
            .min()
            .unwrap_or_default();
        r.deploy_level = r.deploys.level();
        r.level = r.status_level.min(r.watch_level).min(r.deploy_level);
        match r.provenance.as_deref() {
            // Grey, never red: a release from before the line starts gives no verdict on its
            // status or deploy. A tripped watch is a fault in what runs, so it still says.
            Some("legacy") => {
                r.status_level = Level::Neutral;
                r.deploy_level = Level::Neutral;
                r.level = if r.watch_level.calm() {
                    Level::Neutral
                } else {
                    r.watch_level
                };
            }
            Some("outside") => r.level = r.level.min(Level::Warn),
            _ => {}
        }
        r.label = Shown::name(&if r.implicit {
            r.channel.clone()
        } else {
            format!("{} {}", r.channel, r.id)
        });
        r.pinned_text = Shown::sub(&r.pinned.text("not recorded"));
        r.live_text = Shown::sub(&r.live.text("none declared"));
        let none = r.no_deploy();
        r.prev_text = Shown::sub(&r.deploys.prev_text(none));
        r.last_deploy_text = Shown::note(&r.deploys.last_text(now, none));
        r.telemetry_text = Shown::note(&if r.telemetry.is_empty() {
            "none declared".into()
        } else {
            let ok = r.telemetry.iter().filter(|w| w.state == "OK").count();
            let paused = r.telemetry.iter().filter(|w| w.state == "paused").count();
            match paused {
                0 => format!("{ok}/{}", r.telemetry.len()),
                _ => format!("{ok}/{}, {paused} paused", r.telemetry.len()),
            }
        });
    }
    rows.sort_by(|a, b| {
        let key = |r: &Release| (r.level, rank(&r.status));
        (key(a), &a.project, &a.id).cmp(&(key(b), &b.project, &b.id))
    });
    rows
}

/// What RELEASED says with no tag to show: the line not read, a line with nothing recorded, or
/// none declared.
fn no_release(line: Option<&Line>) -> &'static str {
    match line {
        Some(l) if l.error.is_some() => NOT_READ,
        Some(l) if l.glob.is_some() || l.kind != "none" => "not recorded",
        _ => "none declared",
    }
}

/// What LAST DEPLOY says when no channel recorded one: all pinned by hand, none declared, a
/// deploy history not read, or nothing recorded.
fn no_deploy_word(channels: &[Release]) -> &'static str {
    if channels.iter().all(|r| r.pinned.source == "manual") {
        "manual"
    } else if channels.iter().all(|r| r.no_deploy() == "none declared") {
        "none declared"
    } else if channels.iter().any(|r| r.deploys.error.is_some()) {
        NOT_READ
    } else {
        "not recorded"
    }
}

/// The first channel that was read and has a version: only it speaks for what is live.
fn headline(channels: &[Release]) -> Option<&Release> {
    // Only a channel that was read speaks for what is live: an unread one's pin is not.
    let value = Release::version;
    channels.iter().find(|r| !r.unread() && value(r).is_some())
}

/// What is live: every distinct version read in the headline env, so a web and an api that
/// differ both show.
fn live_text(channels: &[Release], head: Option<&Release>) -> String {
    let value = Release::version;
    head.map_or_else(
        || {
            (if channels.iter().all(Release::unread) {
                NOT_READ
            } else {
                "not recorded"
            })
            .into()
        },
        |h| {
            // Every distinct version read in the headline env, so a web and an api that differ
            // both show.
            let mut vs: Vec<String> = vec![];
            for v in channels
                .iter()
                .filter(|r| r.channel == h.channel && !r.unread())
                .filter_map(value)
            {
                if !vs.contains(&v) {
                    vs.push(v);
                }
            }
            let vs = said(&vs);
            if h.implicit {
                vs
            } else {
                format!("{vs} {}", h.channel)
            }
        },
    )
}

/// The app's status (its worst read channel's) and level, from its read channels.
fn status_of(read: &[&Release], channels: &[Release]) -> (String, Level) {
    let status = read
        .iter()
        .map(|r| r.status.as_str())
        .min_by_key(|s| rank(s))
        .unwrap_or(UNREAD)
        .to_string();
    // A tripped watch or failed deploy on an unread channel still says; nothing read is at
    // least amber.
    let says = channels
        .iter()
        .map(Release::says_for_app)
        .min()
        .unwrap_or_default();
    let level = if read.is_empty() {
        says.min(Level::Warn)
    } else {
        says
    };
    (status, level)
}

/// ` (3 none declared)` for the channels that never deployed, else empty.
fn undeployed_text(channels: &[Release]) -> String {
    let undeployed = counts(
        channels
            .iter()
            .filter(|r| !r.implicit && r.deploys.last.is_none())
            .map(|r| {
                if r.deploys.error.is_some() {
                    NOT_READ
                } else {
                    r.no_deploy()
                }
            }),
    );
    if undeployed.is_empty() {
        String::new()
    } else {
        format!(" ({undeployed})")
    }
}

/// One project's settled channels as its app, with its tag history joined to them.
fn app(
    project: &str,
    mut channels: Vec<Release>,
    line: Option<&Line>,
    graph: Option<&Graph>,
    stage: Option<&StageFacts>,
    since: i64,
) -> App {
    channels.sort_by(|a, b| {
        let key = |r: &Release| (r.unread(), r.level, rank(&r.status));
        (env_rank(&a.channel), key(a), &a.id).cmp(&(env_rank(&b.channel), key(b), &b.id))
    });
    let head = headline(&channels);
    let live_text = live_text(&channels, head);
    let lead_env = head
        .or(channels.first())
        .map(|r| r.channel.clone())
        .unwrap_or_default();
    // The headline env leads; the rest keep env order behind it.
    channels.sort_by_key(|r| r.channel != lead_env);
    let lead = channels.iter().filter(|r| r.channel == lead_env).count();
    let read: Vec<&Release> = channels.iter().filter(|r| !r.unread()).collect();
    let (status, level) = status_of(&read, &channels);
    let unread = channels.len() - read.len();
    let last = channels
        .iter()
        .filter(|r| r.deploys.error.is_none())
        .filter_map(|r| r.deploys.last.as_ref().map(|d| (d.at, r)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, r)| r);
    // The sort keeps an env's channels together, so each run of one env is one entry.
    let history = history(project, graph, line, &channels);
    let others: Vec<String> = channels[lead..]
        .chunk_by(|a, b| a.channel == b.channel)
        .map(|env| {
            let words = counts(env.iter().map(|x| x.status.as_str()));
            format!("{} {words}", env[0].channel)
        })
        .collect();
    let (stage, stage_text, stage_level) = staged(stage);
    let coverage = Coverage::of(&channels, &history, since);
    let undeployed = undeployed_text(&channels);
    let no_deploy = no_deploy_word(&channels);
    let no_release = no_release(line);
    let waiting_text = line.map(Line::waiting_text).unwrap_or_default();
    let kind = line.map(|l| l.kind.as_str());
    App {
        project: project.to_string(),
        status_text: Shown::chip(shown(&status)),
        status,
        level,
        live_text: Shown::sub(&live_text),
        channels_text: Shown::note(&counts(channels.iter().map(|r| r.status.as_str()))),
        unread,
        last_deploy_text: last.map_or(Shown::note(no_deploy), |r| r.last_deploy_text.clone()),
        deploy_level: last.map_or(Level::Ok, |r| r.deploy_level),
        others_text: Shown::note(&others.join("; ")),
        lead,
        released_text: released_text(kind, &history, &[], no_release, &waiting_text),
        waiting_text: Shown::note(&waiting_text),
        tag_line: line.map_or("none".into(), |l| l.kind.clone()),
        repo: line.and_then(|l| l.repo.clone()).unwrap_or_default(),
        release_from: line.and_then(|l| l.from.clone()).unwrap_or_default(),
        no_release,
        builds: vec![],
        coverage_text: Shown::note(&coverage.text(since, &undeployed)),
        coverage,
        history,
        channels,
        stage,
        stage_text: Shown::note(&stage_text),
        stage_level,
        stage_rank: None,
        checks: Badge::new(NOT_READ, Level::Warn),
    }
}

/// The settled channels grouped into apps, exceptions first, then by name.
fn apps(
    rows: &[Release],
    lines: &HashMap<String, Line>,
    stages: &HashMap<String, StageFacts>,
    ladder: &[String],
    graph: Option<&Graph>,
    since: i64,
) -> Vec<App> {
    let mut names: Vec<&str> = rows.iter().map(|r| r.project.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let mut out: Vec<App> = names
        .into_iter()
        .map(|p| {
            let channels = rows.iter().filter(|r| r.project == p).cloned().collect();
            let mut a = app(p, channels, lines.get(p), graph, stages.get(p), since);
            a.stage_rank = ladder.iter().position(|s| *s == a.stage);
            a
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |x: &App| (x.level, rank(&x.status));
        (key(a), &a.project).cmp(&(key(b), &b.project))
    });
    out
}

/// `9 channels not read: steam GetAppBetas failed (6), no credential on this machine (...) (3)`, the
/// biggest cause first; empty when the collector read every channel.
/// The app's release history, each shipment linked to its release page.
fn history(
    project: &str,
    graph: Option<&Graph>,
    line: Option<&Line>,
    channels: &[Release],
) -> Vec<Shipment> {
    let mut history = match (graph, line) {
        (Some(g), _) => g.history(project, channels),
        (None, Some(l)) => release_graph::history(l, channels),
        (None, None) => vec![],
    };
    for s in &mut history {
        s.href = crate::release_page::link(project, &s.tag).href();
    }
    history
}

fn gaps(rows: &[Release]) -> String {
    let mut n: Vec<(String, usize)> = vec![];
    for r in rows.iter().filter(|r| r.unread()) {
        let why = r.why_unread();
        match n.iter_mut().find(|(w, _)| *w == why) {
            Some((_, c)) => *c += 1,
            None => n.push((why, 1)),
        }
    }
    if n.is_empty() {
        return String::new();
    }
    let total: usize = n.iter().map(|(_, c)| c).sum();
    n.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let causes: Vec<String> = n.iter().map(|(w, c)| format!("{w} ({c})")).collect();
    format!(
        "{} not read: {}",
        agent_core::fmt::counted(total, "channel"),
        causes.join(", ")
    )
}

/// `4 ok, 1 released, 2 not read`, worst first, each word with its count and none with no rows.
fn counts<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let mut n: Vec<(&str, usize)> = vec![];
    for w in words {
        match n.iter_mut().find(|(s, _)| *s == w) {
            Some((_, c)) => *c += 1,
            None => n.push((w, 1)),
        }
    }
    n.sort_by_key(|(s, _)| rank(s));
    n.iter()
        .map(|(s, c)| format!("{c} {}", shown(s)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn says(apps: &[App]) -> String {
    match apps.len() {
        0 => "no apps".into(),
        1 => format!("1 app: {}", counts(apps.iter().map(|a| a.status.as_str()))),
        n => format!(
            "{n} apps: {}",
            counts(apps.iter().map(|a| a.status.as_str()))
        ),
    }
}

/// Every channel's and every project's raw facts, unjoined: what the release graph reads.
pub fn snapshot(runner: &dyn Runner) -> Result<Snapshot, String> {
    show(runner, None)
}

fn show(runner: &dyn Runner, project: Option<&str>) -> Result<Snapshot, String> {
    let mut argv: Vec<String> = ["release-state", "show", "--json"]
        .map(String::from)
        .to_vec();
    argv.extend(project.map(String::from));
    let raw = runner
        .run(&argv)
        .map_err(|e| format!("release-state show: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("release-state show: {e}"))
}

/// The tab: every app, or what stopped the read. Nothing is carried over from an earlier read, so
/// a failed probe is never shown as the last good value. `items` are the queue's, which join a
/// release's PRs to their rows; none leaves the ROWS cell `-`. Each app's build runs are the
/// builds read's rows, put on with [`Releases::with_builds`].
pub fn read(runner: &dyn Runner, items: &[Item]) -> Releases {
    let question = layout::resolve("releases")
        .map(|t| Shown::sub(t.question))
        .unwrap_or_default();
    match show(runner, None) {
        Ok(s) => {
            let rows = settle(s.rows);
            let registry = project_map::cached();
            let none = HashMap::new();
            let graph = Graph::new(Inputs {
                lines: &s.releases,
                channels: &rows,
                items,
                prs: &[],
                live: &none,
                registry: registry.as_deref(),
                since: s.links.since,
                run_tags: &[],
            });
            let apps = apps(
                &rows,
                &s.releases,
                &s.stages,
                &s.ladder,
                Some(&graph),
                s.links.since,
            );
            let mut total = Coverage::default();
            for a in &apps {
                total.add(&a.coverage);
            }
            let coverage = Shown::note(&total.text(s.links.since, ""));
            let versions = s.links.versions;
            Releases {
                at: s.generated_epoch,
                question,
                summary: Shown::sub(&says(&apps)),
                gaps: Shown::note(&gaps(&rows)),
                coverage,
                apps,
                rows,
                release_runs: None,
                versions,
                errors: Shown::notes(
                    s.stages_error
                        .map(|e| format!("release-state stages: {}", e.full())),
                ),
            }
        }
        Err(e) => Releases {
            question,
            summary: Shown::sub(NOT_READ),
            errors: vec![Shown::note(&e)],
            ..Default::default()
        },
    }
}

/// One project's app as the Projects card's badge, linking to this tab (rule 2).
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Badge {
    /// `v1.19.0 prod, ok; channels 4 ok, 1 released, 2 not read`.
    pub says: crate::display::Shown,
    pub level: Level,
    /// Where its words lead (the page that holds the fact in full), when it knows its project.
    pub link: Option<crate::links::Link>,
}

impl Badge {
    /// A badge that leads nowhere (yet: `linked` adds the page).
    pub fn new(says: impl Into<String>, level: Level) -> Badge {
        Badge {
            says: crate::display::Shown::note(&says.into()),
            level,
            link: None,
        }
    }

    /// This badge, leading to `kind`'s page for `id`.
    pub fn linked(mut self, kind: crate::links::Kind, id: &str) -> Badge {
        self.link = Some(crate::links::Link::to(kind, id));
        self
    }
}

/// True for the error of a host where no refresh has run yet, which the tab says and a project's
/// or an app's page has no reason to.
pub fn unrefreshed(error: &str) -> bool {
    error.contains("no snapshot yet")
}

/// `project`'s channels, worst first; none when no refresh has run on this host yet, which the
/// tab says and a project's page has no reason to. `project` is already a safe name.
pub fn channels(runner: &dyn Runner, project: &str) -> Result<Vec<Release>, String> {
    match show(runner, Some(project)) {
        Ok(s) => Ok(settle(s.rows)),
        Err(e) if unrefreshed(&e) => Ok(vec![]),
        Err(e) => Err(e),
    }
}

/// A project's [`badge`], leading to its releases (`Kind::ProjectReleases`).
pub fn project_badge(rows: &[Release], project: &str) -> Option<Badge> {
    badge(rows).map(|b| b.linked(crate::links::Kind::ProjectReleases, project))
}

/// The badge for a project's [`channels`], the same words as its row on the tab; None when it
/// has none.
pub fn badge(rows: &[Release]) -> Option<Badge> {
    apps(rows, &HashMap::new(), &HashMap::new(), &[], None, 0)
        .into_iter()
        .next()
        .map(|a| {
            let live = if blank(a.live_text.full()) {
                String::new()
            } else {
                format!("{}, ", a.live_text.full())
            };
            Badge::new(
                format!(
                    "{live}{}; channels {}",
                    a.status_text.full(),
                    a.channels_text.full()
                ),
                a.level,
            )
        })
}

/// What one tag of a project shipped, from `release-state changelog --json`: the tag's
/// CHANGELOG.md section, else the merged PRs since the release before it. A project with no
/// release tags has its shipped board versions for tags, and their closed rows for text.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Changelog {
    pub project: String,
    pub tag: String,
    /// The release this one is compared with; None for the first tag.
    pub prev: Option<String>,
    /// `CHANGELOG.md`, `merged PRs` or `board rows`.
    pub source: String,
    /// `v1.0.0..v1.1.0`, the tag alone when it is the first.
    #[serde(rename = "range")]
    pub tag_range: String,
    /// Markdown; empty when the range holds no merged PR.
    #[serde(rename = "text")]
    pub changelog_md: String,
    /// Every tag of the project's line, newest first: what the picker offers.
    pub tags: Vec<String>,
}

impl Changelog {
    /// Where the tag on show sits in the picker, from the newest, 0-based.
    pub fn position(&self) -> Option<usize> {
        self.tags.iter().position(|t| *t == self.tag)
    }

    /// The tag `by` places away in the picker: positive is older. None past either end.
    pub fn neighbour(&self, by: isize) -> Option<&str> {
        let at = self.position()? as isize + by;
        usize::try_from(at)
            .ok()
            .and_then(|i| self.tags.get(i))
            .map(String::as_str)
    }
}

/// Whether a project and tag may be handed to the collector: a name that would read as an option
/// or holds odd characters never is.
pub fn askable(project: &str, tag: Option<&str>) -> bool {
    crate::projects::safe_name(project) && !tag.is_some_and(|t| t.starts_with('-'))
}

/// One tag's changelog, or the newest release's when `tag` is None. The collector checks `tag`
/// against the project's own tags; a name that would read as an option never reaches it.
pub fn changelog(
    runner: &dyn Runner,
    project: &str,
    tag: Option<&str>,
) -> Result<Changelog, String> {
    if !askable(project, tag) {
        return Err("release-state changelog: not a project or tag".into());
    }
    let mut argv: Vec<String> = ["release-state", "changelog", "--json", project]
        .map(String::from)
        .to_vec();
    argv.extend(tag.map(String::from));
    let raw = runner.run(&argv)?;
    serde_json::from_str(&raw).map_err(|e| format!("release-state changelog: {e}"))
}

#[cfg(test)]
mod tests;
