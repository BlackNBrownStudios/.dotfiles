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
use std::collections::HashSet;

use serde::Serialize;

use crate::releases::Level;
use crate::table::{Row, Summary, Val, View};

mod fetch;
mod pick;
mod xml;
pub use fetch::{fetched, load, tier_of, DEFERRED};
pub(crate) use fetch::{reports, safe_repo};
pub use pick::{all_finished, default_of, lanes, pickable, repos, Lane, PickRun};
pub use xml::parse;

/// How many runs of each repo's workflow the picker offers, newest first.
pub const PICK_RUNS: usize = 30;

/// How much older than its lane's newest run a `schedule` run may be and still be the lane's
/// default: the artifact retention (14 days), past which the run has no results to open on.
pub const SCHEDULE_FRESH_SECS: i64 = 14 * 24 * 3600;

/// The most of a failure's text kept per test.
pub const MESSAGE_BYTES: usize = 4000;

/// The lines of an NUnit stack trace kept under its failure's message.
pub const STACK_LINES: usize = 8;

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

/// One failed test of a run, as a reader outside the hub takes it (`hub-cases failed`).
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Failed {
    pub tier: String,
    pub suite: String,
    pub name: String,
    /// NUnit's full name (class and test); empty for bats, whose suite is its file.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fullname: String,
    /// The failure's message, then its stack trace, as `Case::failure_log` keeps them.
    pub message: String,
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

    /// Every failed test, suite by suite in listed order, then in each report's order.
    pub fn failed(&self) -> Vec<Failed> {
        self.suites
            .iter()
            .flat_map(|s| {
                s.cases
                    .iter()
                    .filter(|c| c.result == "failed")
                    .map(move |c| Failed {
                        tier: s.tier.clone(),
                        suite: s.suite.clone(),
                        name: c.test.clone(),
                        fullname: c.fullname.clone(),
                        message: c.failure_log.clone(),
                    })
            })
            .collect()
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

#[cfg(test)]
mod tests;
