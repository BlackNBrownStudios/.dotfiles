//! Which runs the Tests picker offers: each repo's declared test workflows as lanes, and the run
//! each lane and repo opens on.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use project_map::Registry;
use serde::Serialize;

use super::{PICK_RUNS, SCHEDULE_FRESH_SECS};
use crate::builds::{Builds, Run};
use crate::releases::Level;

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

    /// One attempt of a run named by its repo and id, with the repo's artifact globs and store: what
    /// a reader outside the builds ledger loads (`hub-cases failed`, behind ci-failures.py). The
    /// ledger's fields it does not need stay empty.
    pub fn named(reg: Option<&Registry>, repo: &str, id: u64, attempt: u32) -> PickRun {
        PickRun {
            repo: repo.to_string(),
            id,
            attempt,
            branch: String::new(),
            sha: String::new(),
            title: crate::display::Shown::name(""),
            state: String::new(),
            level: Level::Ok,
            started: 0,
            prs: vec![],
            url: String::new(),
            path: String::new(),
            event: String::new(),
            rank: 0,
            artifacts: reg.map(|r| r.test_artifacts(repo)).unwrap_or_default(),
            store: reg.and_then(|r| crate::artifact_store::lister(r, repo)),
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
