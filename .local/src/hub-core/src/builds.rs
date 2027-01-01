//! Infra's CI runs, both surfaces: every CI run of the last 30 days on GitHub and Forgejo, from
//! `schedules-sync`'s run ledger (`~/.local/state/ci/runs.jsonl`), each with the session that owns
//! its branch. The ledger is append-only (a run is written again each time it changes), so a run is
//! its last line. A failed run's log is fetched only when the row is opened (docs/dashboards.md
//! rule 10), through the fetch and cache `jobs::read_log` already has. The opened run's jobs and steps
//! are `detail` (`run_detail`), read from local files only. Releases' Release runs are the
//! same read cut to the runs the graph tied to a release (`Builds::scoped`). Each workflow's times
//! and pass rate are Infra Pipelines' (`pipelines`, through `time_of`).
//!
//! | fact                | home                                                           |
//! |---------------------|----------------------------------------------------------------|
//! | the runs            | `$SCHEDULES_RUNS_LEDGER`, else `<state>/ci/runs.jsonl`          |
//! | when it last synced | `sync.json` beside it: its `generated_at` and a `error` per repo |
//! | the owner session   | fleet-sessions' `state.json`: the live session on the branch, else its PR's item's |
//! | a run's PRs and release | joined on read by `release_graph`, from the PR store, the queue and `release-state` |
//! | the usual run time  | computed on read from the same runs (`time`), nothing stored     |
//! | the pass rate       | computed on read (`verdict`, `pass_by_repo`): the one CI pass rate |
//! | a host's job pass   | computed on read from the job archive (`pass_by_runner`)         |
//! | a run's jobs        | `$SCHEDULES_JOBS_LEDGER`, else `<state>/ci/jobs.jsonl` (`run_detail`) |
//! | a run's class, minutes and $ | its ledger row, written by `schedules-sync` from `.config/ci/run-classes.toml`; the per-class totals are computed on read (`totals`) |
//! | the test quarantine | `$SCHEDULES_QUARANTINE`, else `quarantine.json` beside the ledger (`quarantine`) |
//! | a run's logged tag  | `$SCHEDULES_RUN_TAGS`, else `run-tags.jsonl` beside the ledger (`schedules-sync run-tags`) |

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::display::{Notes, Shown};
use crate::job_archive::JobArchive;
use crate::jobs::{self, LogRef};
use crate::links::{Kind, Link};
use crate::quarantine;
use crate::releases::Level;
use crate::run_detail::{self, RunDetail};
use crate::run_page;
use crate::table::{Row, Sum, Val};

mod page;
mod totals;
pub use page::{eta_text, run_sections, runs_page};
pub use totals::{class_totals, ClassTotal, Window};

/// How long the ledger keeps a run, and so how far back this section reaches.
pub const KEEP_DAYS: i64 = 30;

/// How far back a red run still colours the count line.
pub const RECENT_SECS: i64 = 86400;

/// Where the files live. Each honours the variable its writer reads.
#[derive(Clone, Debug)]
pub struct Paths {
    pub ledger: PathBuf,
    pub sync: PathBuf,
    pub fleet: PathBuf,
    /// The PR store (`release_graph::prs_dir`): what a run's PRs are joined from.
    pub prs: PathBuf,
    /// The job archive: every job of each run, keyed as the ledger is.
    pub jobs: JobArchive,
    /// Each repo's test quarantine and its last nightly's counts.
    pub quarantine: PathBuf,
    /// The tags release runs' logs named, for runs whose title does not carry one.
    pub run_tags: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let state = agent_core::paths::state_home();
        let ledger = env("SCHEDULES_RUNS_LEDGER").unwrap_or_else(|| state.join("ci/runs.jsonl"));
        Paths {
            sync: ledger.with_file_name("sync.json"),
            quarantine: env("SCHEDULES_QUARANTINE")
                .unwrap_or_else(|| ledger.with_file_name("quarantine.json")),
            run_tags: env("SCHEDULES_RUN_TAGS")
                .unwrap_or_else(|| ledger.with_file_name("run-tags.jsonl")),
            ledger,
            fleet: crate::boards::fleet_state(),
            prs: crate::release_graph::prs_dir(),
            jobs: env("SCHEDULES_JOBS_LEDGER")
                .unwrap_or_else(|| state.join("ci/jobs.jsonl"))
                .into(),
        }
    }

    /// Whether a changed file is the ledger, its sync record, the job archive, the quarantine, the
    /// run tags or the flake score: what wakes the section.
    pub fn is_ledger_file(&self, p: &Path) -> bool {
        p == self.ledger
            || p == self.sync
            || self.jobs.is(p)
            || p == self.quarantine
            || p == self.run_tags
            || p == crate::flake::flake_json()
    }
}

/// One CI run as the ledger last wrote it, with the words a row draws.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Run {
    pub forge: String,
    pub repo: String,
    pub id: u64,
    pub attempt: u32,
    pub workflow: String,
    /// The words below are set after the read (`time`, the release graph's join), so a ledger
    /// row never carries them; a kept read does, and reads back whole.
    /// The workflow it pools under (`timed_as`), set by `time`: the WORKFLOW cell, so a run's
    /// own arguments in its name (`only P.Yard`, a run id) stay on its record, not the table.
    #[serde(rename = "name")]
    pub timed_as: String,
    /// The workflow's file in the repo (`.github/workflows/tests.yml`), when the forge gives one.
    pub path: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: crate::display::Shown,
    pub branch: String,
    pub event: String,
    pub sha: String,
    pub status: String,
    /// The forge's verdict once it ended (`success`, `failure`, `cancelled`), none while it runs.
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub url: String,
    /// What the run is for (`gate`, `full`, `release`, `checks`, `unclassed`, ...), stamped by
    /// `schedules-sync`; empty on a row written before classes.
    pub class: String,
    /// Billed runner minutes over its jobs; none until the run's job record is complete.
    pub cost_min: Option<f64>,
    /// Their price at `[rate]`; none until then, and none for a run with a kind that has no rate:
    /// unknown, never $0.
    pub cost_usd: Option<f64>,
    /// It failed and every failed step of its complete job record is a setup step (a checkout
    /// fetch, a runner hook: `.config/ci/run-classes.toml` `[setup]`), so no code of the branch's
    /// is red; stamped by `schedules-sync`, false until then. A reader of a branch's state passes
    /// over it as over a cancelled run.
    pub setup_only: bool,
    /// The PRs it ran for (`release_graph::Graph::run_prs`): joined on read, never stored.
    pub prs: Vec<u64>,
    /// The session working on the branch, else the one whose item landed its PR (several are
    /// joined with a comma); empty for a run no session owns, which is drawn `-`.
    pub owner: String,
    /// The release it deployed or ran on its tag for (`release_graph::Graph::release`).
    pub release: Option<crate::release_graph::RunRelease>,
    /// `running`, `queued`, `green`, `red` or `other` (cancelled, skipped).
    pub state: String,
    pub level: Level,
    /// The project the repo is ([`Run::project`]), set by `settle`: the REPO cell, which a phone
    /// card's one facts line cannot fit as `owner/repo`.
    pub project: String,
    /// When it started (queued: when it was created), unix seconds.
    pub started: i64,
    /// How long it ran; a queued run's wait; a running one's time so far.
    pub took: Option<i64>,
    /// What its workflow usually takes (`time`); none below `USUAL_MIN` finished runs.
    pub usual: Option<Usual>,
    /// A running run's expected end: its start plus the usual median, unix seconds.
    pub eta: Option<i64>,
}

/// A workflow's median and 90th-percentile run time in seconds, over its finished runs.
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq)]
pub struct Usual {
    pub median: i64,
    pub p90: i64,
}

/// Below this many finished runs a workflow has no usual time and its runs no ETA: a guess
/// drawn as a number reads as a fact.
pub const USUAL_MIN: usize = 3;

/// One set of runs' times over the window: a pipeline's USUAL, P90 and PASS (`time_of`).
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct RunTime {
    pub forge: String,
    pub repo: String,
    /// The name its runs are timed under (`timed_as`).
    pub workflow: String,
    /// Finished runs counted: success, failure and timeout. 0 for a workflow only running.
    pub runs: usize,
    pub usual: Option<Usual>,
    pub longest: i64,
    /// The pass rate (`verdict`) of its finished runs, a whole percent.
    pub pass: u32,
    pub running: usize,
}

impl RunTime {
    /// The project the repo is, through the name index (`project_map::canonical`).
    pub fn project(&self) -> String {
        project_map::canonical(&self.repo)
    }
}

impl Run {
    /// Its class as every surface words it: `unclassed` for a row the ledger has not classified.
    pub fn class_label(&self) -> &str {
        if self.class.is_empty() {
            "unclassed"
        } else {
            &self.class
        }
    }

    /// Each PR the run built as `owner/repo#N`, the id a queue item's PR carries.
    pub fn pr_refs(&self) -> Vec<String> {
        self.prs
            .iter()
            .map(|n| format!("{}#{n}", self.repo))
            .collect()
    }

    pub fn key(&self) -> RunKey {
        RunKey {
            forge: self.forge.clone(),
            repo: self.repo.clone(),
            id: self.id,
            attempt: self.attempt,
        }
    }

    /// Finished, so its log no longer changes.
    pub fn done(&self) -> bool {
        matches!(self.state.as_str(), "green" | "red" | "other")
    }

    /// The project the repo is, through the name index (`project_map::canonical`).
    pub fn project(&self) -> String {
        project_map::canonical(&self.repo)
    }
}

/// What names one run in a request: the ledger is looked up by it, so a caller never supplies a
/// URL or a path.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct RunKey {
    pub forge: String,
    pub repo: String,
    /// `run_id` in the job archive and on `/api/builds/detail`.
    #[serde(alias = "run_id")]
    pub id: u64,
    pub attempt: u32,
}

impl Row for Run {
    // `forge`, `event`, `id`, `pr` and `cost` filter without a column on the page: the first two
    // are dropdowns, `id:=` is one run's record (`links::Kind::CiRun`) and `pr:=owner/repo#N` a
    // PR's runs (`Kind::PrRuns`). `release` is the tag the run deployed or ran on (`release_graph`),
    // `-` for the rest; `title` the change it ran on, a PR's or a commit's.
    const COLUMNS: &'static [&'static str] = &[
        "started", "state", "repo", "workflow", "class", "branch", "took", "usual", "eta", "owner",
        "release", "title", "forge", "event", "id", "pr", "cost",
    ];
    const STATES: &'static [&'static str] = &["all", "running", "queued", "red", "green"];
    const FACETS: &'static [&'static str] = &["repo", "forge", "event", "state"];
    const KEY: &'static [&'static str] = &["id"];
    const SUMS: &'static [(&'static str, Sum)] = &[("took", Sum::Secs), ("cost", Sum::Usd)];
    const LEAD: &'static str = "workflow";
    // A workflow runs on many changes, so its name alone repeats: the change it ran on is the fact
    // that tells two `shell tests` cards apart; how long it took waits for a tap.
    const GLANCE: &'static [&'static str] = &["state", "repo", "title"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| match s {
            "" | "-" => Val::None,
            s => Val::Text(s.to_string()),
        };
        match col {
            "started" => Val::Num(self.started as f64),
            "repo" => text(&self.project()),
            "forge" => text(&self.forge),
            // The cell's words, so a sort or a `workflow:` term works on what the row shows.
            "workflow" => text(if self.timed_as.is_empty() {
                &self.workflow
            } else {
                &self.timed_as
            }),
            "class" => Val::Text(self.class_label().to_string()),
            "branch" => text(&self.branch),
            "event" => text(&self.event),
            "state" => text(&self.state),
            "took" => self.took.map_or(Val::None, |n| Val::Num(n as f64)),
            "usual" => self.usual.map_or(Val::None, |u| Val::Num(u.median as f64)),
            "eta" => self.eta.map_or(Val::None, |n| Val::Num(n as f64)),
            "owner" => text(&self.owner),
            "title" => text(self.title.full()),
            "release" => self.release.as_ref().map_or(Val::None, |r| text(&r.tag)),
            "id" => Val::Text(self.id.to_string()),
            "cost" => self.cost_usd.map_or(Val::None, Val::Num),
            "pr" => text(&self.pr_refs().join(" ")),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "pr" => self.pr_refs().into_iter().map(Val::Text).collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state || state == "all"
    }

    /// The workflow opens the run's record; the repo its project.
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "workflow" => Some(Link::to(
                Kind::CiRun,
                format!("{}/{}", self.project(), self.id),
            )),
            "repo" => Some(Link::to(Kind::Project, self.project())),
            _ => None,
        }
    }

    /// A bare word searches what the row says: the owner, the sha, the PR numbers and the
    /// release tag too.
    fn text(&self) -> String {
        let prs: Vec<String> = self.prs.iter().map(|n| format!("#{n}")).collect();
        let tag = self.release.as_ref().map_or("", |r| r.tag.as_str());
        [
            self.repo.as_str(),
            &self.workflow,
            &self.branch,
            &self.event,
            &self.class,
            &self.owner,
            self.title.full(),
            &self.sha,
            &prs.join(" "),
            tag,
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// How the runs divide: what the section's summary and Infra's line count.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Counts {
    pub total: usize,
    pub running: usize,
    pub queued: usize,
    pub red: usize,
    /// Red runs begun within `RECENT_SECS`: what colours a line quoting the counts.
    pub recent_red: usize,
}

impl Counts {
    fn of<'a>(rows: impl IntoIterator<Item = &'a Run>, now: i64) -> Counts {
        let mut c = Counts::default();
        for r in rows {
            c.total += 1;
            match r.state.as_str() {
                "running" => c.running += 1,
                "queued" => c.queued += 1,
                "red" => {
                    c.red += 1;
                    c.recent_red += usize::from(now - r.started < RECENT_SECS);
                }
                _ => {}
            }
        }
        c
    }

    /// `212 runs in 30 days: 3 running, 2 queued, 14 red`.
    pub fn says(&self) -> String {
        format!(
            "{} in {KEEP_DAYS} days: {} running, {} queued, {} red",
            agent_core::fmt::counted(self.total, "run"),
            self.running,
            self.queued,
            self.red
        )
    }

    /// The worst thing the counts say, for the colour of a line that quotes them. A red run
    /// older than `RECENT_SECS` is history: 30 days of runs always hold one.
    pub fn level(&self) -> Level {
        if self.recent_red > 0 {
            Level::Bad
        } else if self.queued > 0 {
            Level::Warn
        } else {
            Level::Ok
        }
    }
}

/// The section's one read. `at` is when the collector last finished a pass (0 when it never has).
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Builds {
    pub at: i64,
    pub counts: Counts,
    /// The counts of the runs tied to a release (`Scope::Release`), taken with `counts`.
    pub released: Counts,
    pub rows: Vec<Run>,
    /// What each class of run cost over the last 24 hours and the window (`class_totals`).
    pub class_totals: Vec<ClassTotal>,
    /// Why the ledger or a repo could not be read: a red line, never a silent blank.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// The run ledger itself could not be read, so no count over `rows` is a count of anything.
    pub unread: bool,
    /// Each repo's test quarantine: Tests' Quarantine table, none when no repo has one.
    pub quarantine: Vec<quarantine::Lane>,
    /// Why quarantine.json did not parse: Tests' red line, not the runs'.
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub quarantine_error: Option<Shown>,
}

/// Which runs a runs table lists: every CI run (Infra's) or the runs the graph tied to a release
/// (it deployed one, or ran on its tag: Releases' Release runs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Release,
}

impl Scope {
    /// agent-web's `scope=`: `release`, else every run.
    pub fn named(s: &str) -> Scope {
        if s == "release" {
            Scope::Release
        } else {
            Scope::All
        }
    }

    pub fn keeps(self, r: &Run) -> bool {
        self == Scope::All || r.release.is_some()
    }
}

/// One scope's runs, borrowed from the read: what a runs table and its heading draw.
pub struct Scoped<'a> {
    pub rows: Vec<&'a Run>,
    pub counts: &'a Counts,
    pub errors: &'a [Shown],
}

impl Scoped<'_> {
    pub fn summary(&self) -> String {
        self.counts.says()
    }
}

impl Builds {
    /// The runs `scope` lists, in the ledger's order.
    pub fn rows_in(&self, scope: Scope) -> Vec<&Run> {
        self.rows.iter().filter(|r| scope.keeps(r)).collect()
    }

    /// The counts the read took of the runs `scope` lists.
    fn counts_in(&self, scope: Scope) -> &Counts {
        match scope {
            Scope::All => &self.counts,
            Scope::Release => &self.released,
        }
    }

    /// The read cut to `scope`, with that scope's counts; `All` is the read as it is.
    pub fn scoped(&self, scope: Scope) -> Scoped<'_> {
        Scoped {
            rows: self.rows_in(scope),
            counts: self.counts_in(scope),
            errors: &self.errors,
        }
    }

    /// A run of `scope` went red in the last `RECENT_SECS`, or the ledger did not read: the count
    /// on the inner tab those runs are on. Older reds are history, as `Counts::level` says.
    pub fn needs_look(&self, scope: Scope) -> bool {
        !self.errors.is_empty() || self.counts_in(scope).level() == Level::Bad
    }

    /// The Releases tab's footer: how many release runs the window holds and how many failed,
    /// linked to Infra's Runs table filtered to `release:*`, the one full home of those rows. A
    /// ledger that could not be read says `not read`, never a count of zero (rule 6).
    pub fn release_line(&self) -> crate::count_line::CountLine {
        let link = Link::to(Kind::ReleaseRuns, "");
        if self.unread {
            return crate::count_line::CountLine::unread("Release runs", link);
        }
        let c = self.counts_in(Scope::Release);
        crate::count_line::CountLine::new(
            "Release runs",
            c.total,
            format!("in {KEEP_DAYS}d, {} failed", c.red),
            c.level(),
            link,
        )
    }

    /// The collector has not finished a pass in longer than its cadence explains.
    pub fn stale(&self, now: i64) -> bool {
        self.at > 0 && now - self.at > STALE_SECS
    }
}

/// `schedules-sync.timer` runs every 10 minutes; a pass older than three of them is late.
pub const STALE_SECS: i64 = 1800;

fn state_of(status: &str, conclusion: Option<&str>) -> &'static str {
    match (status, conclusion.unwrap_or_default()) {
        ("in_progress" | "running", _) => "running",
        ("completed", "success") => "green",
        ("completed", c) if agent_core::ci::failed(c) => "red",
        // waiting on an approval is waiting, never red
        ("completed", "action_required") => "queued",
        ("completed", _) => "other",
        _ => "queued",
    }
}

impl Run {
    /// Sets the words a row draws from the ledger's fields: its state and level, when it started
    /// (`created`, epoch seconds, when the ledger has no start) and how long it has taken.
    pub(crate) fn settle(&mut self, created: i64, now: i64) {
        self.state = state_of(&self.status, self.result.as_deref()).to_string();
        self.project = self.project();
        self.level = match self.state.as_str() {
            "red" => Level::Bad,
            "queued" => Level::Warn,
            _ => Level::Ok,
        };
        let began = self.started_at.as_deref().and_then(crate::fleet::ts);
        self.started = began.unwrap_or(created);
        self.took = match self.state.as_str() {
            "queued" => Some((now - created).max(0)),
            "running" => Some((now - self.started).max(0)),
            _ => self
                .ended_at
                .as_deref()
                .and_then(crate::fleet::ts)
                .map(|e| (e - self.started).max(0)),
        };
    }
}

/// The ledger's runs: each run once, as its last line wrote it, none older than `KEEP_DAYS`,
/// with the words a row draws. The second value counts lines that did not parse.
pub fn parse(text: &str, now: i64) -> (Vec<Run>, usize) {
    match parse_lines(
        text.lines()
            .map(|l| Ok::<_, std::convert::Infallible>(Some(l))),
        now,
    ) {
        Ok(got) => got,
        Err(never) => match never {},
    }
}

/// `parse` over the ledger file as it streams, so its text (54 MB on 2026-12-07) is never held
/// whole: agent-web reads it on every Builds refresh (agent-web-bug-bash-1207). A line that is not
/// UTF-8 is one bad line, so it never hides the runs written after it.
pub fn read_ledger(p: &Path, now: i64) -> Result<(Vec<Run>, usize), String> {
    let at = |e: std::io::Error| format!("{}: {e}", p.display());
    let file = std::fs::File::open(p).map_err(at)?;
    parse_lines(crate::jsonl::lines(std::io::BufReader::new(file)), now).map_err(at)
}

fn parse_lines<S: AsRef<str>, E>(
    lines: impl Iterator<Item = Result<Option<S>, E>>,
    now: i64,
) -> Result<(Vec<Run>, usize), E> {
    let mut by_key: HashMap<RunKey, Run> = HashMap::new();
    let mut bad = 0;
    for line in lines {
        let Some(line) = line? else {
            bad += 1;
            continue;
        };
        let line = line.as_ref();
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Run>(line) {
            Ok(r) => {
                by_key.insert(r.key(), r);
            }
            Err(_) => bad += 1,
        }
    }
    let floor = now - KEEP_DAYS * 86400;
    let mut rows: Vec<Run> = by_key
        .into_values()
        .filter_map(|mut r| {
            let created = crate::fleet::ts(&r.created_at)?;
            (created >= floor).then(|| {
                r.settle(created, now);
                r
            })
        })
        .collect();
    // Live runs first, then the newest: a view the human has not sorted.
    let live = |r: &Run| usize::from(!matches!(r.state.as_str(), "running" | "queued"));
    rows.sort_by(|a, b| {
        (live(a), std::cmp::Reverse(a.started), a.id).cmp(&(
            live(b),
            std::cmp::Reverse(b.started),
            b.id,
        ))
    });
    Ok((rows, bad))
}

/// `generated_at` of `sync.json` as unix seconds, and one line per distinct error the last pass
/// hit: `<repo>: <error>` for one repo, `<error> (<n> repos: <names>)` when several share it, so
/// a rate limit that stops every repo reads once rather than once per repo.
fn synced(text: &str) -> Result<(i64, Vec<String>), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("sync.json: {e}"))?;
    let at = v["generated_at"]
        .as_str()
        .and_then(crate::fleet::ts)
        .unwrap_or(0);
    let mut by_error: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (k, r) in v["repos"].as_object().into_iter().flatten() {
        if let Some(e) = r["error"].as_str() {
            by_error.entry(e).or_default().push(k);
        }
    }
    let mut errors: Vec<String> = by_error
        .into_iter()
        .map(|(e, repos)| match repos[..] {
            [one] => format!("{one}: {e}"),
            _ => {
                let names: Vec<&str> = repos
                    .iter()
                    .map(|k| k.split_once(':').map_or(*k, |(_, r)| r))
                    .collect();
                format!("{e} ({} repos: {})", repos.len(), names.join(", "))
            }
        })
        .collect();
    errors.sort();
    Ok((at, errors))
}

fn read_text(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// What a read joins its runs to beyond its own files: the queue's items (a run's PR -> item ->
/// session) and the `release-state show` read (run -> release), which a page that also draws the
/// releases reads once and hands to both ([`crate::releases::from`]).
pub struct Join<'a> {
    pub snapshot: Result<crate::releases::Snapshot, String>,
    pub items: &'a [crate::queue::Item],
}

/// The channels and tag histories the join's snapshot holds, none without one. A failed read says
/// why in `errors`, except on a host release-state never refreshed on: there no run has a release.
fn joined_facts(
    join: Option<&Join>,
    errors: &mut Vec<Shown>,
) -> (
    Vec<crate::releases::Release>,
    HashMap<String, crate::release_graph::Line>,
) {
    match join.map(|j| &j.snapshot) {
        Some(Ok(s)) => (s.rows.clone(), s.releases.clone()),
        Some(Err(e)) if !crate::releases::unrefreshed(e) => {
            errors.note(format!("run release: {e}"));
            Default::default()
        }
        _ => Default::default(),
    }
}

/// The section: every run in the window, or what stopped the read. The rows that did read are
/// kept beside the errors, and nothing is carried over from an earlier read. With no `join` a
/// run's owner is the live session on its branch only, and it has no release.
pub fn read(paths: &Paths, join: Option<Join>, now: i64) -> Builds {
    let mut out = Builds::default();
    match read_ledger(&paths.ledger, now) {
        Ok((rows, bad)) => {
            if bad > 0 {
                out.errors
                    .note(format!("runs.jsonl: {bad} unreadable line(s) skipped"));
            }
            out.rows = rows;
        }
        Err(e) => {
            out.unread = true;
            out.errors.note(format!("{e} (schedules-sync writes it)"));
        }
    }
    match read_text(&paths.sync).and_then(|t| synced(&t)) {
        Ok((at, errors)) => {
            out.at = at;
            out.errors.extend(Shown::notes(errors));
        }
        Err(e) => out.errors.note(&e),
    }
    // The fleet's state is the owner column's first source; without it the section says so
    // rather than claiming no run has an owner.
    let live = match read_text(&paths.fleet).and_then(|t| {
        serde_json::from_str::<Value>(&t).map_err(|e| format!("{}: {e}", paths.fleet.display()))
    }) {
        Ok(state) => crate::release_graph::live(&state),
        Err(e) => {
            out.errors.note(format!("owner session: {e}"));
            HashMap::new()
        }
    };
    let (prs, errors) = crate::release_graph::read_prs(&paths.prs);
    out.errors.extend(Shown::notes(errors));
    let (channels, lines) = joined_facts(join.as_ref(), &mut out.errors);
    let registry = project_map::cached();
    let (run_tags, errors) = crate::release_graph::read_run_tags(&paths.run_tags);
    out.errors.extend(Shown::notes(errors));
    crate::release_graph::Graph::new(crate::release_graph::Inputs {
        lines: &lines,
        channels: &channels,
        items: join.as_ref().map_or(&[], |j| j.items),
        prs: &prs,
        live: &live,
        registry: registry.as_deref(),
        // The runs draw no release history, so no row cell reads it.
        since: 0,
        run_tags: &run_tags,
    })
    .join(&mut out.rows);
    // The quarantine is absent until a repo has one: no file is no table, not an error.
    if let Ok(text) = read_text(&paths.quarantine) {
        match quarantine::parse(&text) {
            Ok(lanes) => out.quarantine = lanes,
            Err(e) => out.quarantine_error = Some(Shown::note(&e)),
        }
    }
    time(&mut out.rows);
    out.counts = Counts::of(&out.rows, now);
    out.class_totals = class_totals(&out.rows, now);
    out.released = Counts::of(out.rows_in(Scope::Release), now);
    out
}

/// The name a run is timed under: Dependabot's per-update names fold to one per ecosystem, and a
/// run id or sha in a name drops with the `of` before it (`Tests (delta of 42614501160)` is
/// `Tests (delta)`), as does a tag after `of` (`Release builds of v0.5.0-x7`, `of web-v1.1.0`
/// are `Release builds`), so one workflow's runs pool, and a bracket drops this run's arguments
/// (`without_args`). A cut's name carries its version and commit (`Cut v0.5.8 at <sha>`), so
/// every cut is `Cut`.
pub fn timed_as(workflow: &str, path: &str) -> String {
    if crate::release_graph::cut_version(workflow).is_some() {
        return "Cut".into();
    }
    if path.starts_with("dynamic/dependabot/") {
        let eco = workflow.split_whitespace().next().unwrap_or_default();
        return format!("Dependabot ({eco})");
    }
    let workflow = without_args(workflow);
    let mut out: Vec<String> = Vec::new();
    for word in workflow.split_whitespace() {
        let core = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let id = core.len() >= 7
            && core.chars().all(|c| c.is_ascii_hexdigit())
            && core.chars().any(|c| c.is_ascii_digit());
        // What `release_graph::titled` reads as a tag: a word with a digit after `of`.
        let tag = out.last().is_some_and(|w| w == "of") && core.chars().any(|c| c.is_ascii_digit());
        let id = id || tag;
        if !id {
            out.push(word.to_string());
            continue;
        }
        if out.last().is_some_and(|w| w == "of") {
            out.pop();
        }
        let tail = &word[word
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
            .len()..];
        match out.last_mut() {
            Some(w) => w.push_str(tail),
            None if !tail.is_empty() => out.push(tail.to_string()),
            None => {}
        }
    }
    out.join(" ")
}

/// A name's bracket up to its first item that is a run's argument, `only <x>` or one with a
/// digit: `Tests (affected, only P.Yard, all red)` is `Tests (affected)`, while `Deploy (eu, us)`
/// names a workflow and stays whole.
fn without_args(workflow: &str) -> String {
    let (Some(o), Some(c)) = (workflow.find('('), workflow.rfind(')')) else {
        return workflow.to_string();
    };
    if o >= c {
        return workflow.to_string();
    }
    let items: Vec<&str> = workflow[o + 1..c].split(',').collect();
    let arg = |i: &&str| i.trim().starts_with("only ") || i.contains(|d: char| d.is_ascii_digit());
    let keep = items
        .iter()
        .skip(1)
        .position(arg)
        .map_or(items.len(), |p| p + 1);
    format!(
        "{}({}){}",
        &workflow[..o],
        items[..keep].join(","),
        &workflow[c + 1..]
    )
}

/// Runs counted by `agent_core::ci::verdict`, the one CI pass rate (each attempt is a run, so a red
/// re-run to green is one red and one green; Pipelines' PASS and `hub ci pass` count with it) and how many of them succeeded; `pass` is their share, 0..1 to four
/// places, none when no run counted.
#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Pass {
    pub runs: usize,
    pub green: usize,
    pub pass: Option<f64>,
}

impl Pass {
    fn add(&mut self, conclusion: Option<&str>) {
        if let Some(green) = agent_core::ci::verdict(conclusion) {
            self.count(green);
        }
    }

    fn count(&mut self, green: bool) {
        self.runs += 1;
        self.green += usize::from(green);
        self.pass = Some((self.green as f64 / self.runs as f64 * 1e4).round() / 1e4);
    }

    /// The share as a whole percent, 0 when no run counted.
    pub fn percent(&self) -> u32 {
        (self.green * 100)
            .checked_div(self.runs)
            .unwrap_or_default() as u32
    }
}

/// A `Pass` and the runs it leaves out as cancelled. `cancelled_share` is cancelled of the runs
/// that finished as passed, failed or cancelled (skipped and neutral are in none), so it is
/// `cancelled / (runs + cancelled)`: `runs` here is the rate's own count and leaves the cancels
/// out. None when no run was any of the three. The rate stays `verdict`'s (a cancel is neither).
#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Finished {
    #[serde(flatten)]
    pub counted: Pass,
    pub cancelled: usize,
    pub cancelled_share: Option<f64>,
}

impl std::ops::Deref for Finished {
    type Target = Pass;
    fn deref(&self) -> &Pass {
        &self.counted
    }
}

impl Finished {
    fn add(&mut self, conclusion: Option<&str>) {
        self.counted.add(conclusion);
        self.cancelled += usize::from(conclusion == Some("cancelled"));
        let ran = self.counted.runs + self.cancelled;
        self.cancelled_share =
            (ran > 0).then(|| (self.cancelled as f64 / ran as f64 * 1e4).round() / 1e4);
    }
}

/// One repo's pass rate over a window, whole and per workflow (`timed_as`).
#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct RepoPass {
    #[serde(flatten)]
    pub all: Finished,
    pub workflows: BTreeMap<String, Finished>,
}

/// The pass rate of every repo's runs created in `[since, until)`, keyed `<forge>:<repo>`, on
/// `branch` alone when one is given: what `hub ci pass` prints.
pub fn pass_by_repo(
    rows: &[Run],
    since: i64,
    until: i64,
    branch: Option<&str>,
) -> BTreeMap<String, RepoPass> {
    let mut out: BTreeMap<String, RepoPass> = BTreeMap::new();
    for r in rows {
        let created = crate::fleet::ts(&r.created_at).unwrap_or(i64::MIN);
        if created < since || created >= until || branch.is_some_and(|b| r.branch != b) {
            continue;
        }
        let repo = out.entry(format!("{}:{}", r.forge, r.repo)).or_default();
        repo.all.add(r.result.as_deref());
        repo.workflows
            .entry(timed_as(&r.workflow, &r.path))
            .or_default()
            .add(r.result.as_deref());
    }
    out
}

/// A runner's slots as one group: its name less the slot number, so `aws-burst-1-unity-pool-3`
/// and `-4` are `aws-burst-1-unity-pool`, judged together whatever kind of job each slot ran (one slot
/// takes unity, light and heavy), and a host's other registrations (`-dotfiles-private-`) apart.
/// A name with no slot number (`mac-mini-mac`) is its own group. An ARC pod
/// (`arc-repo-dotfiles-runner-xzsf2`, a new name for every job) is its scale set's, the name less
/// the pod's five-character suffix.
pub fn slots_of(runner: &str) -> &str {
    if let Some((set, pod)) = runner.rsplit_once('-') {
        if set.ends_with("-runner")
            && pod.len() == 5
            && pod
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return set;
        }
    }
    runner
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .strip_suffix('-')
        .unwrap_or(runner)
}

/// The pass rate (`verdict`) of each runner group's (`slots_of`) last `last` jobs that completed
/// before `until`, from the job archive: what `hub ci hosts` prints. A GitHub-hosted job is
/// no host's, so it is left out, and so is a job `verdict` does not count (cancelled, skipped).
/// Hosted is told by the runner name (`run_detail::hosted`). A line that does not parse is an
/// error, not a skip: a window of 50 short of its jobs reads as a real rate.
/// With `since`, a group whose newest counted job completed before it is left out: a retired host
/// keeps its last jobs in the archive for good, and a host that is down is `runners_down`'s, not a
/// pass rate with no job behind it.
pub fn pass_by_runner(
    archive: &JobArchive,
    since: Option<i64>,
    until: i64,
    last: usize,
) -> Result<BTreeMap<String, Pass>, String> {
    // A counted job as its group and (completed, id, green), so a sort puts the newest last.
    let counted = |j: &run_detail::Job| {
        let runner = j
            .runner_name
            .as_deref()
            .filter(|r| !r.is_empty() && !run_detail::hosted(r))?;
        let green = agent_core::ci::verdict(j.result.as_deref())?;
        let done = run_detail::ts(&j.completed_at).filter(|&t| t < until)?;
        Some((slots_of(runner).to_string(), (done, j.id, green)))
    };
    let (runs, bad) = archive.read(
        |_| true,
        |r| {
            let jobs: Vec<_> = r.jobs.iter().filter_map(counted).collect();
            (!jobs.is_empty()).then_some(jobs)
        },
    )?;
    if bad > 0 {
        return Err(format!(
            "{archive}: job archive lines that do not parse: {bad}"
        ));
    }
    let mut by: BTreeMap<String, Vec<(i64, u64, bool)>> = BTreeMap::new();
    for (group, job) in runs.into_values().flatten() {
        by.entry(group).or_default().push(job);
    }
    Ok(by
        .into_iter()
        .filter_map(|(group, mut jobs)| {
            jobs.sort_unstable();
            if since.is_some_and(|s| jobs.last().is_none_or(|&(done, _, _)| done < s)) {
                return None;
            }
            let mut pass = Pass::default();
            for &(_, _, green) in jobs.iter().rev().take(last) {
                pass.count(green);
            }
            Some((group, pass))
        })
        .collect())
}

/// The run times and pass rate (`verdict`) of one set of runs, its names left blank: `time`'s
/// per workflow, and any other grouping a view times (a pipeline's runs).
pub fn time_of<'a>(runs: impl IntoIterator<Item = &'a Run>) -> RunTime {
    let (mut took, mut pass, mut running) = (vec![], Pass::default(), 0);
    for r in runs {
        running += usize::from(r.state == "running");
        if !r.done() {
            continue;
        }
        pass.add(r.result.as_deref());
        // A startup failure never ran its jobs, so its seconds would drag the usual time down.
        let ran = matches!(
            r.result.as_deref(),
            Some("success" | "failure" | "timed_out")
        );
        let timed = ran && r.started_at.is_some();
        if let (true, Some(t)) = (timed, r.took) {
            took.push(t);
        }
    }
    took.sort_unstable();
    let at = |pct| agent_core::percentile(&took, pct).copied();
    let usual = (took.len() >= USUAL_MIN)
        .then(|| {
            Some(Usual {
                median: at(50)?,
                p90: at(90)?,
            })
        })
        .flatten();
    RunTime {
        runs: took.len(),
        usual,
        longest: took.last().copied().unwrap_or_default(),
        pass: pass.percent(),
        running,
        ..Default::default()
    }
}

/// Each row's name (`timed_as`), usual time and, running, its ETA, from its workflow's runs in `rows`; it returns
/// those per-workflow times (`RunTime`), which only its tests read now. Only a run `verdict` counts is timed: a cancelled or skipped run
/// stopped early and would pull the median down. A running run past its workflow's p90 turns amber.
pub fn time(rows: &mut [Run]) -> Vec<RunTime> {
    type Key = (String, String, String);
    let key = |r: &Run| {
        (
            r.forge.clone(),
            r.repo.clone(),
            timed_as(&r.workflow, &r.path),
        )
    };
    let mut by: HashMap<Key, Vec<&Run>> = HashMap::new();
    for r in rows.iter() {
        by.entry(key(r)).or_default().push(r);
    }
    let mut out: Vec<RunTime> = by
        .into_iter()
        .map(|((forge, repo, workflow), runs)| RunTime {
            forge,
            repo,
            workflow,
            ..time_of(runs)
        })
        .filter(|t| t.runs > 0 || t.running > 0)
        .collect();
    // Total, so the table never reshuffles between reads: the full repo and forge break a tie.
    out.sort_by_cached_key(|t| {
        (
            t.project(),
            std::cmp::Reverse(t.runs),
            t.workflow.clone(),
            t.repo.clone(),
            t.forge.clone(),
        )
    });
    let usual: HashMap<Key, Usual> = out
        .iter()
        .filter_map(|t| {
            Some((
                (t.forge.clone(), t.repo.clone(), t.workflow.clone()),
                t.usual?,
            ))
        })
        .collect();
    for r in rows.iter_mut() {
        let k = key(r);
        r.usual = usual.get(&k).copied();
        r.timed_as = k.2;
        if r.state != "running" {
            continue;
        }
        if let Some(u) = r.usual {
            r.eta = Some(r.started + u.median);
            if r.took.is_some_and(|t| t > u.p90) {
                r.level = Level::Warn;
            }
        }
    }
    out
}

/// The cap on the runs the TUI's Runs section draws at once; the rest are one search or chip
/// away. The web pages the same list instead (`layout::page_rows("runs")`).
pub const LIST_ROWS: usize = 100;

/// The runs query a run's page names (`links::Kind::CiRun`, `<repo>/<id>`, the repo as its column
/// reads): its repo and id, as a Forgejo run id is an index within its repo. A bare id is that id
/// in any repo.
pub fn run_query(page: &str) -> String {
    match page.trim().rsplit_once('/') {
        Some((repo, id)) => format!("repo:={repo} id:={id}"),
        None => format!("id:={}", page.trim()),
    }
}

/// The first `LIST_ROWS` of `rows`, and how many were left out.
pub fn cap(rows: Vec<&Run>) -> (Vec<&Run>, usize) {
    let more = rows.len().saturating_sub(LIST_ROWS);
    (rows.into_iter().take(LIST_ROWS).collect(), more)
}

/// The run `key` names, from the ledger, and whether a later attempt of the same run exists.
pub fn find(paths: &Paths, key: &RunKey, now: i64) -> Result<(Run, bool), String> {
    let (rows, _) = read_ledger(&paths.ledger, now)?;
    let run = rows
        .iter()
        .find(|r| r.key() == *key)
        .ok_or("that run is not in the ledger (older than 30 days, or never synced)")?;
    let later = rows.iter().any(|r| {
        (r.forge.as_str(), r.repo.as_str(), r.id) == (run.forge.as_str(), run.repo.as_str(), run.id)
            && r.attempt > run.attempt
    });
    Ok((run.clone(), later))
}

/// The tail of a run's log, fetched on open. A finished GitHub run goes through `jobs::read_log`
/// (the failed steps, else the whole log, cached once because the API budget is shared); a live
/// one says so; a Forgejo run's log is read per job (`job_log`), so its row points at the jobs.
pub fn log(
    paths: &Paths,
    jobs_paths: &jobs::Paths,
    key: &RunKey,
    now: i64,
) -> Result<String, String> {
    let (run, superseded) = find(paths, key, now)?;
    // `gh run view` and the log cache know the run, not its attempt: they would serve the latest
    // attempt's log under this one's row.
    if superseded {
        return Ok(format!(
            "Attempt {} was re-run; the hub reads only the latest attempt's log. Open {}/attempts/{}\n",
            run.attempt, run.url, run.attempt
        ));
    }
    match run.forge.as_str() {
        "github" => jobs::read_log(
            jobs_paths,
            &LogRef::Gh {
                url: run.url.clone(),
                done: run.done(),
            },
        ),
        _ => Ok(format!(
            "A Forgejo run's log is read per job: open a job of this run, or {}\n",
            run.url
        )),
    }
}

/// The run `key` names, opened: its header and jobs, and the five
/// sections of its page (`run_page`). The jobs come from the archive; a GitHub run the archive has
/// not finished is read once from GitHub (`run_page::live_record`, kept `LIVE_TTL_SECS`).
/// `o.builds` is the joined read the run is found in, so its PRs, owner and release are the table's.
pub fn detail(o: &run_page::Env, key: &RunKey) -> Result<RunDetail, String> {
    let run = find_in(o.builds, key)?;
    let mut attempts: Vec<u32> = o
        .builds
        .rows
        .iter()
        .filter(|r| (&r.forge, &r.repo, r.id) == (&run.forge, &run.repo, run.id))
        .map(|r| r.attempt)
        .collect();
    attempts.sort_unstable();
    let (rec, live_error) = job_record(o, run);
    let mut d = run_detail::build(run, rec.as_ref(), attempts, o.now);
    d.page = Some(run_page::page(
        o,
        run,
        rec.as_ref(),
        live_error.as_deref(),
        &d,
    ));
    Ok(d)
}

fn find_in<'a>(b: &'a Builds, key: &RunKey) -> Result<&'a Run, String> {
    b.rows
        .iter()
        .find(|r| r.key() == *key)
        .ok_or_else(|| "that run is not in the ledger (older than 30 days, or never synced)".into())
}

/// A run's job record: the archive's when it is complete, else a live read of a GitHub run, else
/// the partial archive one with why the live read failed. A missing archive is no record.
fn job_record(o: &run_page::Env, run: &Run) -> (Option<run_detail::Record>, Option<String>) {
    let key = run.key();
    let id = key.id.to_string();
    let (mut records, _) = (o.paths.jobs)
        .read(|l| l.contains(&id), |r| (r.key() == key).then_some(r))
        .unwrap_or_default();
    let archived = records.remove(&key);
    if archived.as_ref().is_some_and(|r| r.complete) || run.forge != "github" {
        return (archived, None);
    }
    match run_page::live_record(o, run) {
        Ok(live) => (Some(live), None),
        Err(e) => (archived, Some(e)),
    }
}

/// Why a job's log was not served: the request names something the run does not hold (a missing
/// run, a job of another run, one still going), or a read upstream failed.
#[derive(Debug, PartialEq)]
pub enum JobLogError {
    Refused(String),
    Upstream(String),
}

impl std::fmt::Display for JobLogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (JobLogError::Refused(m) | JobLogError::Upstream(m)) = self;
        f.write_str(m)
    }
}

/// The log of one job of run `key`. `id` must be a job of that run, in the archive or the live
/// read, so no other URL is ever fetched.
pub fn job_log(
    o: &run_page::Env,
    jobs_paths: &jobs::Paths,
    key: &RunKey,
    id: u64,
) -> Result<String, JobLogError> {
    use JobLogError::{Refused, Upstream};
    let run = find_in(o.builds, key).map_err(Refused)?;
    let forgejo = run.forge == "forgejo";
    if !forgejo && run.forge != "github" {
        return Err(Refused(format!("no log reader for a {} run", run.forge)));
    }
    let (rec, _) = job_record(o, run);
    let held = if forgejo {
        rec.ok_or_else(|| Refused("the job archive holds no jobs for this run yet".into()))?
    } else {
        run_page::record_of(o, run, rec.as_ref()).map_err(Upstream)?
    };
    let job = run_page::job_in(held, run, id).map_err(Refused)?;
    if job.result.is_none() {
        return Err(Refused(format!(
            "job {} has not ended: its forge serves the log once it does",
            job.job
        )));
    }
    let url = job.url.ok_or_else(|| {
        Refused(if forgejo {
            "Forgejo serves this repo's run pages to a logged-in browser only: the archive holds its jobs, not their steps or logs".into()
        } else {
            "the job archive holds no page for this job".into()
        })
    })?;
    let at = if forgejo {
        LogRef::Forgejo {
            repo: run.repo.clone(),
            run: run.id,
            job: forgejo_job_index(&url)
                .ok_or_else(|| Refused(format!("not a Forgejo job page: {url}")))?,
        }
    } else {
        LogRef::Gh { url, done: true }
    };
    jobs::read_log(jobs_paths, &at).map_err(Upstream)
}

/// The job index a Forgejo run page URL ends in (`.../actions/runs/<run>/jobs/<index>`).
fn forgejo_job_index(url: &str) -> Option<u64> {
    url.rsplit_once("/jobs/")?.1.parse().ok()
}

/// `detail` as the surfaces call it: the project map from its cache, git and gh through the system.
pub fn open_detail(
    builds: &Builds,
    paths: &Paths,
    cache: &Path,
    key: &RunKey,
    now: i64,
) -> Result<RunDetail, String> {
    let registry = project_map::cached();
    let env = run_page::Env {
        builds,
        paths,
        cache,
        runner: &crate::session_actions::System,
        registry: registry.as_deref(),
        now,
    };
    detail(&env, key)
}

/// `job_log` as the surfaces call it: gh through the system, the cache the job logs are kept in.
pub fn open_job_log(
    builds: &Builds,
    paths: &Paths,
    jobs_paths: &jobs::Paths,
    key: &RunKey,
    id: u64,
    now: i64,
) -> Result<String, JobLogError> {
    let env = run_page::Env {
        builds,
        paths,
        cache: &jobs_paths.cache,
        runner: &crate::session_actions::System,
        registry: None,
        now,
    };
    job_log(&env, jobs_paths, key, id)
}

#[cfg(test)]
mod tests;
