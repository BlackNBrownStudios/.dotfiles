//! Infra's CI Tests section: what each finished run of a repo's declared test workflow said, suite
//! by suite and test by test, from the artifacts the workflow uploads its results in (a tier's
//! shards each upload one). A repo declares its workflows and the artifact names in the registry
//! (`testWorkflows` and `testArtifacts` on its tracker); a repo that declares no workflow lists no
//! runs. The runs come from the builds ledger; an artifact is fetched only when its run is read
//! (docs/dashboards.md rule 10) and kept under the hub cache, since a finished run's artifacts never
//! change and their source drops them after its retention. A repo that declares an `artifactStore`
//! keeps them in the home store and is read from it alone (`artifact_store::get`); any other repo
//! is read from GitHub with `gh run download`: the run's one `junit.<attempt>` bundle when it has it, else each
//! artifact (`from_github`).
//!
//! | fact                    | home                                                              |
//! |-------------------------|-------------------------------------------------------------------|
//! | which runs have results | the builds ledger: finished runs of a workflow the repo declares    |
//! | which workflows count   | the registry: `trackers.<repo>.testWorkflows`, each one a lane, in declaration order |
//! | a lane's default run    | the latest `schedule` (nightly) run of the lane within `SCHEDULE_FRESH_SECS` of its newest run, else its newest (`lanes`) |
//! | a repo's default run    | the default of its first declared lane that has a finished run (`default_of`) |
//! | which artifacts         | the registry: `trackers.<repo>.testArtifacts`, else `junit-*`      |
//! | where they are          | the registry: `trackers.<repo>.artifactStore`'s lister, else GitHub |
//! | a suite or a test       | `<cache>/junit/<repo>-<run>-<attempt>/<artifact>/**/{report,results}.xml` |
//! | the tier                | the artifact's name after the glob's prefix: `junit-ui-tmux-3.8` is `ui`, `test-runs-playmode-3` is `playmode` |
//! | a quarantined test      | a failure whose full name the repo's quarantine holds (`quarantine::Lane::held`) |
//!
//! The results are read by a small scanner here rather than a new XML dependency. A bats JUnit
//! report (`report.xml`) has `testsuite`, `testcase` and a `failure`, `error` or `skipped` child.
//! An NUnit file (`results.xml`, Unity's) has `test-case` elements, read as one suite per class;
//! a test in several files of one tier (a shard rerun) is the newest file's.
//!
//! The per-case ledger (`cases`, `hub-cases ingest`, docs/operations/test-ledger.md) reads the same
//! runs, every finished one (`all_finished`), once each, through `fetched`, and keeps one row per
//! execution (a `repeatIteration` and a case's `label` are read here for it).

use agent_core::fmt::counted;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use project_map::Registry;
use serde::Serialize;

use crate::artifact_store;
use crate::builds::{Builds, Run};
use crate::display::Notes;
use crate::releases::Level;
use crate::session_actions::Runner;
use crate::table::{Row, Summary, Val, View};

/// How many runs of each repo's workflow the picker offers, newest first.
pub const PICK_RUNS: usize = 30;
/// How much older than its lane's newest run a `schedule` run may be and still be the lane's
/// default: the artifact retention (14 days), past which the run has no results to open on.
pub const SCHEDULE_FRESH_SECS: i64 = 14 * 24 * 3600;
/// The most of a failure's text kept per test.
pub const MESSAGE_BYTES: usize = 4000;
/// The lines of an NUnit stack trace kept under its failure's message.
pub const STACK_LINES: usize = 8;

/// A run the picker offers.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct PickRun {
    pub repo: String,
    pub id: u64,
    pub attempt: u32,
    pub branch: String,
    pub sha: String,
    pub title: crate::display::Shown,
    pub state: String,
    pub level: Level,
    pub started: i64,
    pub prs: Vec<u64>,
    pub url: String,
    /// The workflow file it ran (`Run.path`): the lane it belongs to.
    pub path: String,
    /// What started it (`Run.event`): `schedule` for a nightly.
    pub event: String,
    /// The workflow's place among the repo's declared `testWorkflows`; lanes list in this order.
    #[serde(skip)]
    pub rank: usize,
    /// The artifact name globs its results are in (`project_map::Registry::test_artifacts`).
    #[serde(skip)]
    pub artifacts: Vec<String>,
    /// The repo's store lister (`artifact_store::lister`): None reads GitHub, an error is the
    /// run's error and never a fall back to GitHub.
    #[serde(skip)]
    pub store: Option<Result<PathBuf, String>>,
}

impl PickRun {
    pub(crate) fn of(r: &Run) -> PickRun {
        PickRun {
            repo: r.repo.clone(),
            id: r.id,
            attempt: r.attempt,
            branch: r.branch.clone(),
            sha: r.sha.chars().take(7).collect(),
            title: r.title.clone(),
            state: r.state.clone(),
            level: r.level,
            started: r.started,
            prs: r.prs.clone(),
            url: r.url.clone(),
            path: r.path.clone(),
            event: r.event.clone(),
            rank: 0,
            artifacts: vec![],
            store: None,
        }
    }

    /// Its artifact globs, `junit-*` when none were given.
    pub(crate) fn globs(&self) -> Vec<&str> {
        match self.artifacts.as_slice() {
            [] => vec![project_map::DEFAULT_TEST_ARTIFACTS],
            a => a.iter().map(String::as_str).collect(),
        }
    }
}

/// The finished runs of each repo's declared test workflows, newest first, one per run id (its
/// latest attempt), at most `PICK_RUNS` per workflow so a busy workflow never pushes a quiet one
/// out: a cancelled or skipped run uploaded nothing worth listing. With no registry no repo
/// declares any.
pub fn pickable(b: &Builds, registry: Option<&Registry>) -> Vec<PickRun> {
    let Some(reg) = registry else {
        return vec![];
    };
    // a lane keeps its newest `PICK_RUNS` and, past them, its latest `schedule` run, so a busy
    // PR workflow never pushes the nightly the lane opens on out of the list
    let mut kept: HashMap<(&str, &str), usize> = HashMap::new();
    let mut nightly: HashSet<(&str, &str)> = HashSet::new();
    finished(b, reg)
        .into_iter()
        .filter(|(r, _)| {
            let lane = (r.repo.as_str(), r.path.as_str());
            let n = kept.entry(lane).or_default();
            *n += 1;
            let first_nightly = r.event == "schedule" && nightly.insert(lane);
            *n <= PICK_RUNS || first_nightly
        })
        .map(|(r, rank)| pick_of(reg, r, rank))
        .collect()
}

/// Every finished run of the repos' declared test workflows, newest first, uncapped: the case
/// ledger (`cases`) reads each one once, where the picker offers `PICK_RUNS` a lane.
pub fn all_finished(b: &Builds, registry: Option<&Registry>) -> Vec<PickRun> {
    let Some(reg) = registry else {
        return vec![];
    };
    // a repo's globs and lister are one lookup, not one per run of a 30-day ledger
    let mut per_repo: HashMap<&str, PickRun> = HashMap::new();
    finished(b, reg)
        .into_iter()
        .map(|(r, rank)| {
            let own = per_repo
                .entry(r.repo.as_str())
                .or_insert_with(|| pick_of(reg, r, rank));
            PickRun {
                rank,
                ..PickRun {
                    artifacts: own.artifacts.clone(),
                    store: own.store.clone(),
                    ..PickRun::of(r)
                }
            }
        })
        .collect()
}

fn pick_of(reg: &Registry, r: &Run, rank: usize) -> PickRun {
    PickRun {
        rank,
        artifacts: reg.test_artifacts(&r.repo),
        store: crate::artifact_store::lister(reg, &r.repo),
        ..PickRun::of(r)
    }
}

/// The ledger's runs of each declared workflow, one per run id (its latest attempt), with the
/// workflow's place among the repo's `testWorkflows`.
fn finished<'a>(b: &'a Builds, reg: &Registry) -> Vec<(&'a Run, usize)> {
    let mut declared: HashMap<&str, Vec<String>> = HashMap::new();
    let mut best: Vec<(&Run, usize)> = vec![];
    // each run's place in `best`, so a ledger of many rows is walked once, not once per run
    let mut at: HashMap<(&str, u64), usize> = HashMap::new();
    for r in b
        .rows
        .iter()
        .filter(|r| r.forge == "github" && matches!(r.state.as_str(), "green" | "red"))
    {
        let workflows = declared
            .entry(r.repo.as_str())
            .or_insert_with(|| reg.test_workflows(&r.repo));
        let Some(rank) = workflows.iter().position(|w| *w == r.path) else {
            continue;
        };
        match at.get(&(r.repo.as_str(), r.id)) {
            Some(&i) if best[i].0.attempt < r.attempt => best[i].0 = r,
            Some(_) => {}
            None => {
                at.insert((r.repo.as_str(), r.id), best.len());
                best.push((r, rank));
            }
        }
    }
    best
}

/// The repos `runs` (from `pickable`) offer, the one with the newest run first.
pub fn repos(runs: &[PickRun]) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    for r in runs {
        if !out.contains(&r.repo.as_str()) {
            out.push(&r.repo);
        }
    }
    out
}

/// One declared test workflow of a repo with at least one finished run.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Lane<'a> {
    pub repo: &'a str,
    /// The workflow file, as `testWorkflows` names it.
    pub workflow: &'a str,
    /// Its finished runs, newest first.
    pub runs: Vec<&'a PickRun>,
    /// The run the lane opens on: its latest fresh `schedule` (nightly) run, else its newest.
    pub default: &'a PickRun,
}

/// The lanes of `runs` (from `pickable`): the repos newest run first, each one's workflows in the
/// order the registry declares them. A workflow with no finished run has no lane.
pub fn lanes(runs: &[PickRun]) -> Vec<Lane<'_>> {
    repos(runs)
        .into_iter()
        .flat_map(|repo| repo_lanes(runs.iter().filter(|r| r.repo == repo).collect()))
        .collect()
}

/// The lanes of one repo's `runs`, newest first.
fn repo_lanes(runs: Vec<&PickRun>) -> Vec<Lane<'_>> {
    let mut lanes: Vec<Lane> = vec![];
    for r in runs {
        match lanes.iter_mut().find(|l| l.workflow == r.path) {
            Some(l) => l.runs.push(r),
            None => lanes.push(Lane {
                repo: &r.repo,
                workflow: &r.path,
                runs: vec![r],
                default: r,
            }),
        }
    }
    for l in &mut lanes {
        let newest = l.default.started;
        if let Some(n) = l
            .runs
            .iter()
            .find(|r| r.event == "schedule" && newest - r.started <= SCHEDULE_FRESH_SECS)
        {
            l.default = n;
        }
    }
    lanes.sort_by_key(|l| l.default.rank);
    lanes
}

/// The run a repo's Tests open on: the default of its first declared lane.
pub fn default_of<'a>(runs: &'a [PickRun], repo: &str) -> Option<&'a PickRun> {
    repo_lanes(runs.iter().filter(|r| r.repo == repo).collect())
        .first()
        .map(|l| l.default)
}

/// One test of a suite.
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Case {
    /// The test's name as its runner reports it, what a search and the `name` column match.
    #[serde(rename = "name")]
    pub test: String,
    /// NUnit's full name, what a quarantine entry names; bats has none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fullname: String,
    /// `passed`, `failed`, `quarantined` or `skipped`.
    pub result: String,
    pub time: f64,
    /// The failure's text and stack trace, or the reason it was skipped, as the runner wrote
    /// them: the page shows it as a log and the flake rules match it by regex.
    #[serde(rename = "message")]
    pub failure_log: String,
    /// When its results file's run started, so a rerun's result replaces the earlier one.
    #[serde(skip)]
    pub at: String,
    /// NUnit's `repeatIteration` property: which pass of a `-repeat` run this execution was.
    #[serde(skip)]
    pub repeat: Option<u32>,
    /// NUnit's `label` on the test-case (`Cancelled`, `Error`, `Invalid`), empty when it has none.
    #[serde(skip)]
    pub nunit_label: String,
}

/// One bats file, or one NUnit class, of one tier.
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Suite {
    pub tier: String,
    pub suite: String,
    pub tests: usize,
    pub passed: usize,
    pub failed: usize,
    /// Failures of tests the repo's quarantine holds: amber, not counted as failed.
    pub quarantined: usize,
    pub skipped: usize,
    pub time: f64,
    /// `failed` when any test failed, else `quarantined`, else `skipped` when any was, else
    /// `passed`.
    pub state: String,
    pub level: Level,
    #[serde(skip)]
    pub cases: Vec<Case>,
    /// What a bare search word is matched against: the suite, its tier and its test names, lowercased.
    #[serde(skip)]
    hay: String,
}

impl Suite {
    /// This suite's counts and search text without its tests, for a total over many suites.
    pub fn counts_only(&self) -> Self {
        Suite {
            tier: self.tier.clone(),
            suite: self.suite.clone(),
            tests: self.tests,
            passed: self.passed,
            failed: self.failed,
            quarantined: self.quarantined,
            skipped: self.skipped,
            time: self.time,
            state: self.state.clone(),
            level: self.level,
            cases: vec![],
            hay: self.hay.clone(),
        }
    }

    /// A suite of these tests, its counts and state worked out from them.
    pub fn new(tier: &str, suite: &str, cases: Vec<Case>) -> Self {
        let mut s = Suite {
            tier: tier.into(),
            suite: suite.into(),
            cases,
            ..Default::default()
        };
        s.settle();
        s
    }

    fn settle(&mut self) {
        let n = |r: &str| self.cases.iter().filter(|c| c.result == r).count();
        self.tests = self.cases.len();
        self.failed = n("failed");
        self.quarantined = n("quarantined");
        self.skipped = n("skipped");
        self.passed = n("passed");
        let (state, level) = match (self.failed, self.quarantined, self.skipped) {
            (0, 0, 0) => ("passed", Level::Ok),
            (0, 0, _) => ("skipped", Level::Ok),
            (0, _, _) => ("quarantined", Level::Warn),
            _ => ("failed", Level::Bad),
        };
        self.state = state.to_string();
        self.level = level;
        let mut hay = format!("{}\n{}", self.suite, self.tier);
        for c in &self.cases {
            hay.push('\n');
            hay.push_str(&c.test);
        }
        self.hay = hay.to_lowercase();
    }

    fn rank(&self) -> u8 {
        rank_of(&self.state)
    }
}

/// A suite's state or a test's result in the order they list: the worst first.
fn rank_of(result: &str) -> u8 {
    match result {
        "failed" => 0,
        "quarantined" => 1,
        "skipped" => 2,
        _ => 3,
    }
}

/// A suite's state chips and its tests' alike: a suite is in the state of its worst test.
const RESULTS: &[&str] = &["all", "failed", "quarantined", "skipped", "passed"];

impl Row for Case {
    const COLUMNS: &'static [&'static str] = &["result", "name", "time"];
    const STATES: &'static [&'static str] = RESULTS;
    const FACETS: &'static [&'static str] = &[];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["result", "time"];
    const STATUS: &'static str = "result";

    fn val(&self, col: &str) -> Val {
        match col {
            "result" => Val::Text(self.result.clone()),
            "name" => Val::Text(self.test.clone()),
            "time" => Val::Num(self.time),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        state == "all" || self.result == state
    }

    /// A bare word finds a test by its name, its NUnit full name or its failure's text.
    fn text(&self) -> String {
        [&self.test, &self.fullname, &self.failure_log]
            .map(|s| s.as_str())
            .join("\n")
            .to_lowercase()
    }
}

impl Row for Suite {
    const COLUMNS: &'static [&'static str] = &[
        "state",
        "tier",
        "suite",
        "tests",
        "failed",
        "quarantined",
        "skipped",
        "time",
    ];
    const STATES: &'static [&'static str] = RESULTS;
    const FACETS: &'static [&'static str] = &["tier"];
    const LEAD: &'static str = "suite";
    const GLANCE: &'static [&'static str] = &["state", "tier", "failed"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let num = |n: usize| Val::Num(n as f64);
        match col {
            "state" => Val::Text(self.state.clone()),
            "tier" => Val::Text(self.tier.clone()),
            "suite" => Val::Text(self.suite.clone()),
            "tests" => num(self.tests),
            "failed" => num(self.failed),
            "quarantined" => num(self.quarantined),
            "skipped" => num(self.skipped),
            "time" => Val::Num(self.time),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        state == "all" || self.state == state
    }

    /// A bare word finds the suite holding a test of that name.
    fn text(&self) -> String {
        self.hay.clone()
    }
}

/// What a run's suites add up to.
#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub suites: usize,
    pub tests: usize,
    pub passed: usize,
    /// Real failures only: a quarantined one is `quarantined`.
    pub failed: usize,
    pub quarantined: usize,
    pub skipped: usize,
    pub failed_suites: usize,
    pub time: f64,
}

pub fn totals(suites: &[Suite]) -> Totals {
    let mut t = Totals {
        suites: suites.len(),
        ..Default::default()
    };
    for s in suites {
        t.tests += s.tests;
        t.passed += s.passed;
        t.failed += s.failed;
        t.quarantined += s.quarantined;
        t.skipped += s.skipped;
        t.failed_suites += usize::from(s.failed > 0);
        t.time += s.time;
    }
    t
}

impl Totals {
    /// `2915 tests in 98 suites: 3 failed, 12 skipped, 2900 passed`, with `, 2 quarantined`
    /// after the failed when any were.
    pub fn says(&self) -> String {
        let held = match self.quarantined {
            0 => String::new(),
            n => format!(", {n} quarantined"),
        };
        format!(
            "{} in {}: {} failed{held}, {} skipped, {} passed",
            counted(self.tests, "test"),
            counted(self.suites, "suite"),
            self.failed,
            self.skipped,
            self.passed
        )
    }
}

/// The rows to draw and the one line a run with no failure, quarantined ones included, folds to
/// (docs/dashboards.md rule 4).
/// Only the plain view folds: any query, chip or sort is the human asking for those rows. The
/// way open is the `passed` chip.
pub fn fold<'a>(view: &View, rows: Vec<&'a Suite>, t: &Totals) -> (Vec<&'a Suite>, Option<String>) {
    if !view.is_default() || t.failed > 0 || t.quarantined > 0 || rows.is_empty() {
        return (rows, None);
    }
    (vec![], Some(format!("All green: {}", t.says())))
}

/// A run's results as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loaded {
    pub suites: Vec<Suite>,
    /// A report that could not be read; the rest still list.
    pub errors: Vec<crate::display::Shown>,
    /// Why there is nothing to list when that is not a fault.
    pub note: Option<crate::display::Shown>,
}

impl Loaded {
    /// The note's whole words, for a page that draws them as a plain line.
    pub fn note_words(&self) -> Option<String> {
        self.note.as_ref().map(|n| n.full().to_string())
    }

    /// These results with each failure of a test in `held` (a quarantine's names) marked
    /// `quarantined`. Applied per read, so the cached results never go stale on a quarantine change.
    pub fn quarantined(&self, held: &HashSet<&str>) -> Loaded {
        let mut out = self.clone();
        if held.is_empty() {
            return out;
        }
        for s in &mut out.suites {
            let mut hit = false;
            for c in &mut s.cases {
                if c.result == "failed" && held.contains(c.fullname.as_str()) {
                    c.result = "quarantined".into();
                    hit = true;
                }
            }
            if hit {
                s.settle();
            }
        }
        sort(&mut out.suites);
        out
    }

    /// The tests of one suite the view keeps, worst first and then in the report's order unless
    /// it sorts, with the summary over every one and its links in that order; a surface pages
    /// them (`table::page`).
    pub fn cases(&self, tier: &str, suite: &str, view: &View) -> Option<(Vec<&Case>, Summary)> {
        let s = self
            .suites
            .iter()
            .find(|s| s.tier == tier && s.suite == suite)?;
        let (mut cases, mut table) = view.summary(&s.cases);
        if view.sort.is_empty() {
            cases.sort_by_key(|c| rank_of(&c.result));
        }
        table.links = crate::table::links(&cases);
        Some((cases, table))
    }
}

/// Where a run's artifacts are kept.
/// A run's download dir, keyed on its globs too: a repo whose `testArtifacts` change fetches its
/// runs again rather than reading what the old globs left. The default globs keep the bare name.
fn run_dir(cache: &Path, repo: &str, id: u64, attempt: u32, globs: &[&str]) -> PathBuf {
    let base = format!("{}-{id}-{attempt}", repo.replace('/', "_"));
    if globs == [project_map::DEFAULT_TEST_ARTIFACTS] {
        return cache.join("junit").join(base);
    }
    let key: String = globs
        .join("+")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '+' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cache.join("junit").join(format!("{base}-{key}"))
}

/// Where a download lands before it is renamed into place, so a half-fetched run is never read.
/// A repo name may hold a dot (`.dotfiles`), so the suffix is appended, not swapped in.
fn part_dir(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dir.with_file_name(name)
}

pub(crate) fn safe_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.chars().all(|c| c == '.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), None) if ok(a) && ok(b))
}

const NONE_MARK: &str = ".none";

/// The one artifact tests.yml's gate job uploads with every `junit-*` artifact of the run in it, one
/// directory each. It names the attempt, so a rerun that made none is not read from the attempt before
/// it, and it matches no `junit-*`, so a read by glob never counts a result twice.
fn bundle(attempt: u32) -> String {
    format!("junit.{attempt}")
}

fn none_note(globs: &[&str], store: bool) -> String {
    let globs = globs.join(" or ");
    if store {
        format!("the artifact store holds no {globs} artifact of this run (it ran before the workflow put them there, or the store's retention has dropped them)")
    } else {
        format!("this run uploaded no {globs} artifact (it ran before the workflow did, or GitHub's retention has dropped them)")
    }
}

/// `name` against `glob`: `*` is any run of characters, `?` any one. A store repo's globs are
/// matched here (`gh run download` matches a GitHub repo's), so `from_store` refuses any other syntax.
fn matches(glob: &str, name: &str) -> bool {
    fn go(g: &[u8], n: &[u8]) -> bool {
        match (g.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&g[1..], n) || (!n.is_empty() && go(g, &n[1..])),
            (Some(b'?'), Some(_)) => go(&g[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&g[1..], &n[1..]),
            _ => false,
        }
    }
    go(glob.as_bytes(), name.as_bytes())
}

/// Makes each fetch's staging dir its own, so two reads of one run never share one.
static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Downloads a run's artifacts that match its globs into its directory, once, from the repo's
/// artifact store when it declares one and from GitHub otherwise; false when the store holds none.
/// GitHub's none leaves a marker so it is not asked again. The store's none is not kept, since a
/// run read as it ends may be read before its last put; nor is any other failure, so the next read
/// retries. New globs are a new dir (`run_dir`), so they fetch again. For a store repo, a run
/// GitHub had nothing for (read before the repo moved its results to the store) is asked of the
/// store.
fn fetch(dir: &Path, run: &PickRun, runner: &dyn Runner) -> Result<bool, String> {
    let kept = || dir.is_dir() && !(run.store.is_some() && dir.join(NONE_MARK).exists());
    if kept() {
        return Ok(true);
    }
    if !safe_repo(&run.repo) {
        return Err(format!("not a repository name: {}", run.repo));
    }
    let n = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = PathBuf::from(format!(
        "{}-{}-{n}",
        part_dir(dir).display(),
        std::process::id()
    ));
    std::fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let got = match &run.store {
        Some(script) => script
            .clone()
            .and_then(|s| from_store(&part, run, &s, runner)),
        None => from_github(&part, run, &gh).map(|_| true),
    };
    if !matches!(got, Ok(true)) {
        let _ = std::fs::remove_dir_all(&part);
        return got;
    }
    // GitHub's none, replaced by the store's results: moved aside first so a rename lands whole.
    let old = part.with_extension("old");
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the run's old results dir aside"
    )]
    let replaced = dir.is_dir() && std::fs::rename(dir, &old).is_ok();
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the fetched results dir to its name, whole"
    )]
    let landed = std::fs::rename(&part, dir);
    if replaced {
        let _ = std::fs::remove_dir_all(&old);
    }
    match landed {
        Ok(()) => Ok(true),
        // another read of the run landed it first
        Err(_) if kept() => {
            let _ = std::fs::remove_dir_all(&part);
            Ok(true)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&part);
            Err(format!("{}: {e}", dir.display()))
        }
    }
}

/// The run's artifacts that match its globs, each extracted from the store into `part/<name>`;
/// false when there are none. The lister is asked once per glob's literal prefix, so it lists only
/// those names and never the whole repo's store.
fn from_store(
    part: &Path,
    run: &PickRun,
    script: &Path,
    runner: &dyn Runner,
) -> Result<bool, String> {
    let globs = run.globs();
    if let Some(g) = globs.iter().find(|g| g.contains(['[', '{'])) {
        return Err(format!(
            "testArtifacts {g}: a store repo's globs take only * and ?"
        ));
    }
    let mut prefixes: Vec<&str> = globs
        .iter()
        .map(|g| g.split(['*', '?']).next().unwrap_or_default())
        .collect();
    prefixes.sort();
    prefixes.dedup();
    let mut names = vec![];
    for p in prefixes {
        let listed = artifact_store::ls(runner, &run.repo, script, p, run.id)
            .map_err(|e| format!("artifact store: {e}"))?;
        names.extend(
            listed
                .into_iter()
                .map(|l| l.artifact)
                .filter(|n| globs.iter().any(|g| matches(g, n))),
        );
    }
    names.sort();
    names.dedup();
    for n in &names {
        let plain = !n.starts_with(['-', '.'])
            && n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !plain {
            return Err(format!("artifact store: not an artifact name: {n}"));
        }
        artifact_store::get(runner, &run.repo, script, n, run.id, &part.join(n))
            .map_err(|e| format!("artifact store get {n}: {e}"))?;
    }
    Ok(!names.is_empty())
}

/// What one `gh run download` came to.
#[derive(Debug, PartialEq)]
enum Download {
    Got,
    /// The run holds no artifact at all.
    Empty,
    /// It holds some, none of them asked for.
    NoMatch,
}

/// The gh wrapper's exit for a read it will not make until a budget resets.
// mechanism: the wrapper's exit code, no operator choice
const GH_DEFERRED: i32 = 75;

/// How the error of a read the wrapper deferred starts, so a caller with more runs to read stops.
pub const DEFERRED: &str = "gh deferred the read";

/// gh's exit and stderr as what the download came to. gh has one exit for every failure, so its two
/// ways to say "none" are told by their words.
fn told(code: Option<i32>, stderr: &str) -> Result<Download, String> {
    let why = || crate::reading::failure(stderr.trim());
    match code {
        Some(0) => Ok(Download::Got),
        Some(GH_DEFERRED) => Err(format!("{DEFERRED}: {}", why())),
        _ if stderr.contains("no valid artifacts") => Ok(Download::Empty),
        _ if stderr.contains("no artifact matches any") => Ok(Download::NoMatch),
        _ => Err(format!("gh run download: {}", why())),
    }
}

fn gh(args: &[String]) -> Result<Download, String> {
    let out = fleet_base::output(Command::new("gh").args(args)).map_err(|e| format!("gh: {e}"))?;
    told(out.status.code(), &String::from_utf8_lossy(&out.stderr))
}

/// The run's artifacts that match its globs, each into `part/<name>`, or the none marker. gh spends
/// one API call per artifact, and a full run has about 40, so the default globs are first asked for as
/// `bundle`. A run without it (older, or its gate did not get that far) is read one by one.
fn from_github(
    part: &Path,
    run: &PickRun,
    gh: &dyn Fn(&[String]) -> Result<Download, String>,
) -> Result<(), String> {
    let globs = run.globs();
    let ask = |which: &[&str]| {
        let id = run.id.to_string();
        let dir = part.to_string_lossy();
        let mut args = vec!["run", "download", &id, "-R", &run.repo];
        args.extend(which);
        args.extend(["-D", &dir]);
        gh(&args.into_iter().map(String::from).collect::<Vec<_>>())
    };
    let mut got = Download::NoMatch;
    if globs == [project_map::DEFAULT_TEST_ARTIFACTS] {
        got = ask(&["-n", &bundle(run.attempt)])?;
    }
    if got == Download::NoMatch {
        let each: Vec<&str> = globs.iter().flat_map(|g| ["-p", *g]).collect();
        got = ask(&each)?;
    }
    if got != Download::Got {
        std::fs::write(part.join(NONE_MARK), "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A run's artifacts on disk under `cache`, downloaded on the first ask: the directory holding one
/// folder per artifact, or None when the run has none (its source dropped them, or it uploaded no
/// match for its globs).
pub fn fetched(
    cache: &Path,
    run: &PickRun,
    runner: &dyn Runner,
) -> Result<Option<PathBuf>, String> {
    let dir = run_dir(cache, &run.repo, run.id, run.attempt, &run.globs());
    if !fetch(&dir, run, runner)? || dir.join(NONE_MARK).exists() {
        return Ok(None);
    }
    Ok(Some(dir))
}

/// The tier an artifact's name says: its first word after the literal prefix of the glob it
/// matched, so `junit-unit-1` is `unit` and `test-runs-playmode-3` is `playmode`.
pub fn tier_of(artifact: &str, globs: &[&str]) -> String {
    globs
        .iter()
        .map(|g| g.split(['*', '?', '[']).next().unwrap_or_default())
        .filter(|pre| !pre.is_empty())
        .find_map(|pre| artifact.strip_prefix(pre))
        .unwrap_or(artifact)
        .split('-')
        .next()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn reports(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() && depth > 0 {
            reports(&p, depth - 1, out);
        } else if p
            .file_name()
            .is_some_and(|n| n == "report.xml" || n == "results.xml")
        {
            out.push(p);
        }
    }
}

/// The results of `run`: downloaded on first read, then read from the kept files. Blocks on `gh`
/// or the store's lister (run by `runner`).
pub fn load(cache: &Path, run: &PickRun, runner: &dyn Runner) -> Result<Loaded, String> {
    let dir = run_dir(cache, &run.repo, run.id, run.attempt, &run.globs());
    let globs = run.globs();
    let mut out = Loaded::default();
    if !fetch(&dir, run, runner)? {
        out.note = Some(crate::display::Shown::note(&none_note(&globs, true)));
        return Ok(out);
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Err(format!("{}: unreadable", dir.display()));
    };
    let mut artifacts: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    artifacts.sort();
    for art in artifacts {
        let name = art.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let tier = tier_of(name, &globs);
        let mut files = vec![];
        reports(&art, 3, &mut files);
        for f in files {
            let parsed = std::fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|x| parse(&x, &tier));
            match parsed {
                Ok(s) => out.suites.extend(s),
                Err(e) => out.errors.note(format!("{name}: {e}")),
            }
        }
    }
    if out.suites.is_empty() && out.errors.is_empty() {
        out.note = Some(crate::display::Shown::note(
            &if dir.join(NONE_MARK).exists() {
                none_note(&globs, false)
            } else {
                "the artifacts hold no test report".to_string()
            },
        ));
    }
    out.suites = merged(out.suites);
    sort(&mut out.suites);
    Ok(out)
}

fn sort(suites: &mut [Suite]) {
    suites.sort_by(|a, b| (a.rank(), &a.tier, &a.suite).cmp(&(b.rank(), &b.tier, &b.suite)));
}

/// One suite per (tier, file or class): a tier uploaded by several artifacts (the tmux versions
/// of the ui tier) runs the same file in each, and the rows, the totals and an opened suite count
/// them as one. A named NUnit test is kept once, from the newest file: a shard that reran it
/// reports it again, and only the last run says what it is now.
fn merged(suites: Vec<Suite>) -> Vec<Suite> {
    let mut out: Vec<Suite> = vec![];
    for s in suites {
        let Some(o) = out
            .iter_mut()
            .find(|o| o.tier == s.tier && o.suite == s.suite)
        else {
            out.push(s);
            continue;
        };
        if s.cases.iter().all(|c| c.fullname.is_empty()) {
            o.time += s.time;
            o.cases.extend(s.cases);
        } else {
            for c in s.cases {
                let same = o
                    .cases
                    .iter_mut()
                    .find(|k| !c.fullname.is_empty() && k.fullname == c.fullname);
                match same {
                    Some(k) if c.at >= k.at => *k = c,
                    Some(_) => {}
                    None => o.cases.push(c),
                }
            }
            o.time = o.cases.iter().map(|c| c.time).sum();
        }
        o.settle();
    }
    out
}

/// `name` of an attribute list, unescaped.
fn attr(attrs: &[(String, String)], name: &str) -> String {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&j| j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The attributes of a tag's inside (`name a="1" b='2'`), after the name.
fn attrs_of(s: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = s.trim_start();
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let body = &after[1..];
        let Some(end) = body.find(q) else { break };
        out.push((key, unescape(&body[..end])));
        rest = body[end + 1..].trim_start();
    }
    out
}

/// The index of the `>` that closes the tag `s` opens, skipping any inside a quoted value.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn clip(s: String) -> String {
    let mut s = crate::reading::in_repo(&s).trim().to_string();
    if s.len() > MESSAGE_BYTES {
        let mut cut = MESSAGE_BYTES;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n...");
    }
    s
}

/// One piece of a document as the scanner sees it.
enum Tok<'a> {
    /// Character data, unescaped; a CDATA section's comes as written.
    Text(String),
    Open {
        name: &'a str,
        attrs: Vec<(String, String)>,
        empty: bool,
    },
    Close(&'a str),
}

/// Walks `xml` piece by piece until `f` returns false. A comment, CDATA section, declaration or
/// tag that never closes is an error, so a truncated download is not read as a short run.
fn scan<'a>(xml: &'a str, mut f: impl FnMut(Tok<'a>) -> bool) -> Result<(), String> {
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        if lt > 0 && !f(Tok::Text(unescape(&rest[..lt]))) {
            return Ok(());
        }
        rest = &rest[lt..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let end = body.find("-->").ok_or("a comment never closes")?;
            rest = &body[end + 3..];
            continue;
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("a CDATA section never closes")?;
            if !f(Tok::Text(body[..end].to_string())) {
                return Ok(());
            }
            rest = &body[end + 3..];
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = rest.find('>').ok_or("a declaration never closes")?;
            rest = &rest[end + 1..];
            continue;
        }
        let end = tag_end(&rest[1..]).ok_or("a tag never closes")?;
        let inside = &rest[1..1 + end];
        rest = &rest[end + 2..];
        let tok = if let Some(name) = inside.strip_prefix('/') {
            Tok::Close(name.trim())
        } else {
            let empty = inside.ends_with('/');
            let inside = inside.trim_end_matches('/');
            let (name, attrs) = inside
                .split_once(char::is_whitespace)
                .map_or((inside, ""), |(n, a)| (n, a));
            Tok::Open {
                name,
                attrs: attrs_of(attrs),
                empty,
            }
        };
        if !f(tok) {
            return Ok(());
        }
    }
    Ok(())
}

/// The suites of one results file, each tagged with `tier`: an NUnit file when its root is
/// `test-run`, else a bats JUnit report. An empty report has none.
pub fn parse(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut root = "";
    scan(xml, |t| match t {
        Tok::Open { name, .. } => {
            root = name;
            false
        }
        _ => true,
    })?;
    if root == "test-run" {
        parse_nunit(xml, tier)
    } else {
        parse_junit(xml, tier)
    }
}

fn parse_junit(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut suites = vec![];
    let mut suite: Option<Suite> = None;
    let mut case: Option<Case> = None;
    let mut detail = false;
    scan(xml, |t| {
        match t {
            Tok::Text(text) => {
                if let (Some(c), true) = (case.as_mut(), detail) {
                    c.failure_log.push_str(&text);
                }
            }
            Tok::Close(name) => match name {
                "testsuite" => {
                    if let Some(mut s) = suite.take() {
                        s.settle();
                        suites.push(s);
                    }
                }
                "testcase" => {
                    if let (Some(c), Some(s)) = (case.take(), suite.as_mut()) {
                        s.cases.push(Case {
                            failure_log: clip(c.failure_log),
                            ..c
                        });
                    }
                }
                "failure" | "error" | "skipped" => detail = false,
                _ => {}
            },
            Tok::Open { name, attrs, empty } => {
                let time = |a: &[(String, String)]| attr(a, "time").parse::<f64>().unwrap_or(0.0);
                match name {
                    "testsuite" => {
                        let mut s = Suite {
                            tier: tier.to_string(),
                            suite: crate::reading::in_repo(&attr(&attrs, "name")),
                            time: time(&attrs),
                            ..Default::default()
                        };
                        if empty {
                            s.settle();
                            suites.push(s);
                        } else {
                            suite = Some(s);
                        }
                    }
                    "testcase" => {
                        let c = Case {
                            test: attr(&attrs, "name"),
                            result: "passed".into(),
                            time: time(&attrs),
                            ..Default::default()
                        };
                        if empty {
                            if let Some(s) = suite.as_mut() {
                                s.cases.push(c);
                            }
                        } else {
                            case = Some(c);
                        }
                    }
                    "failure" | "error" | "skipped" => {
                        if let Some(c) = case.as_mut() {
                            // A skip never hides a failure the same test also reported.
                            if name != "skipped" || c.result != "failed" {
                                c.result = if name == "skipped" {
                                    "skipped"
                                } else {
                                    "failed"
                                }
                                .into();
                            }
                            c.failure_log.push_str(&attr(&attrs, "message"));
                            detail = !empty;
                            if detail && !c.failure_log.is_empty() {
                                c.failure_log.push('\n');
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    })?;
    if suite.is_some() || case.is_some() {
        return Err("the report ends inside a testsuite".into());
    }
    Ok(suites)
}

/// NUnit's result as a test's: Inconclusive is skipped, and Warning passed with a note.
fn nunit_result(r: &str) -> &'static str {
    match r {
        "Passed" | "Warning" => "passed",
        "Failed" => "failed",
        _ => "skipped",
    }
}

/// A test-case being read: the failure's or skip's message and stack trace come in as text
/// under it and are joined when it closes.
struct Open {
    class: String,
    case: Case,
    /// The elements open inside the test-case, to tell its failure's message from its output's.
    path: Vec<String>,
    message: String,
    stack: String,
}

/// The tests of one NUnit results file, one suite per class in the order they first appear. A
/// suite's time is its tests' summed: the file times the classes it ran, not the class.
fn parse_nunit(xml: &str, tier: &str) -> Result<Vec<Suite>, String> {
    let mut at = String::new();
    let mut suites: Vec<Suite> = vec![];
    let mut open: Option<Open> = None;
    let mut put = |class: String, c: Case| match suites.iter_mut().find(|s| s.suite == class) {
        Some(s) => s.cases.push(c),
        None => suites.push(Suite {
            tier: tier.to_string(),
            suite: class,
            cases: vec![c],
            ..Default::default()
        }),
    };
    scan(xml, |t| {
        match (t, open.as_mut()) {
            (
                Tok::Open {
                    name: "test-run",
                    attrs,
                    ..
                },
                _,
            ) => {
                at = attr(&attrs, "start-time");
            }
            (
                Tok::Open {
                    name: "test-case",
                    attrs,
                    empty,
                },
                None,
            ) => {
                let case = Case {
                    test: attr(&attrs, "name"),
                    fullname: attr(&attrs, "fullname"),
                    result: nunit_result(&attr(&attrs, "result")).into(),
                    time: attr(&attrs, "duration").parse().unwrap_or(0.0),
                    failure_log: String::new(),
                    at: at.clone(),
                    repeat: None,
                    nunit_label: attr(&attrs, "label"),
                };
                let class = attr(&attrs, "classname");
                if empty {
                    put(class, case);
                } else {
                    open = Some(Open {
                        class,
                        case,
                        path: vec![],
                        message: String::new(),
                        stack: String::new(),
                    });
                }
            }
            (
                Tok::Open {
                    name: "property",
                    attrs,
                    empty,
                },
                Some(o),
            ) => {
                if attr(&attrs, "name") == "repeatIteration" {
                    o.case.repeat = attr(&attrs, "value").parse().ok();
                }
                if !empty {
                    o.path.push("property".to_string());
                }
            }
            (Tok::Open { name, empty, .. }, Some(o)) if !empty => o.path.push(name.to_string()),
            (Tok::Close("test-case"), Some(_)) => {
                let Open {
                    class,
                    mut case,
                    message,
                    stack,
                    ..
                } = open.take().expect("matched Some");
                let stack: Vec<&str> = stack.trim().lines().take(STACK_LINES).collect();
                let mut text = message.trim().to_string();
                if !stack.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&stack.join("\n"));
                }
                case.failure_log = clip(text);
                put(class, case);
            }
            (Tok::Close(_), Some(o)) => {
                o.path.pop();
            }
            (Tok::Text(text), Some(o)) => {
                let path: Vec<&str> = o.path.iter().map(String::as_str).collect();
                match path.as_slice() {
                    ["failure" | "reason", "message"] => o.message.push_str(&text),
                    ["failure", "stack-trace"] => o.stack.push_str(&text),
                    _ => {}
                }
            }
            _ => {}
        }
        true
    })?;
    if open.is_some() {
        return Err("the results end inside a test-case".into());
    }
    for s in &mut suites {
        s.time = s.cases.iter().map(|c| c.time).sum();
        s.settle();
    }
    Ok(suites)
}

#[cfg(test)]
mod tests;
