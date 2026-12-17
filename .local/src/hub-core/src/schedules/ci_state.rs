//! `schedules-sync`'s state.json as read: the repos, their scheduled workflows, jobs and runs.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::display::Shown;

/// `schedules-sync`'s state.json: the one parse of it, which the Schedules rows and
/// `pipelines` both read.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiState {
    pub generated_at: Option<String>,
    pub repos: Vec<CiRepo>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiRepo {
    pub repo: String,
    pub base: String,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    /// The scheduled workflows on the base.
    pub workflows: Vec<CiWorkflow>,
    /// The other workflow files on the base, path to blob sha.
    pub unscheduled: BTreeMap<String, String>,
    /// The repo's night set (`config/ci/nightly.json`); None when it has none.
    pub night: Option<NightSet>,
}

/// `config/ci/nightly.json` on a repo's base: workflow file name to the run title the nightly starts
/// first (`night`), starts once that step finished (`wide`), or holds back (`held`).
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct NightSet {
    pub night: BTreeMap<String, String>,
    pub wide: BTreeMap<String, String>,
    pub held: BTreeMap<String, String>,
    pub sha: String,
    /// Why the file did not read as a night set.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiWorkflow {
    pub path: String,
    #[serde(rename = "name")]
    pub workflow: String,
    /// Its `cron:` lines as the file writes them (`0 2 * * *`).
    pub crons: Vec<String>,
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub purpose: Option<Shown>,
    pub jobs: Vec<CiJob>,
    pub runs: Vec<CiRun>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiJob {
    pub id: String,
    #[serde(rename = "name")]
    pub job: Option<String>,
    /// The ids of the jobs it waits on.
    #[serde(rename = "needs")]
    pub deps: Vec<String>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct CiRun {
    pub url: String,
    pub created_at: Option<String>,
    pub ended_at: Option<String>,
    pub status: String,
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    /// None while the job archive lacks the run's attempt (schedules-sync writes null: unknown).
    pub failed_jobs: Option<Vec<String>>,
}

/// state.json's text parsed, or why it did not.
pub fn ci_state(text: &str) -> Result<CiState, String> {
    serde_json::from_str(text).map_err(|e| format!("state.json: {e}"))
}

/// Where `schedules-sync` writes state.json: `$SCHEDULES_STATE`, else under `home`.
pub fn state_path(home: &str) -> PathBuf {
    agent_core::paths::env_path("SCHEDULES_STATE").unwrap_or_else(|| {
        agent_core::paths::state_under(Path::new(home)).join("schedules/state.json")
    })
}

/// The job graph as its layers: `Plan -> PlayMode -> PlayMode report`.
pub fn layers(jobs: &[CiJob]) -> String {
    let mut depth: HashMap<&str, usize> = HashMap::new();
    // One pass settles at least one more layer, and there are at most as many layers as jobs.
    for _ in 0..jobs.len() {
        for j in jobs {
            let d = j
                .deps
                .iter()
                .filter_map(|n| depth.get(n.as_str()))
                .map(|d| d + 1)
                .max();
            depth.insert(&j.id, d.unwrap_or(0));
        }
    }
    let mut by: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for j in jobs {
        by.entry(depth[j.id.as_str()])
            .or_default()
            .push(j.job.as_deref().unwrap_or(&j.id));
    }
    let names: Vec<String> = by.values().map(|l| l.join(", ")).collect();
    names.join(" -> ")
}
