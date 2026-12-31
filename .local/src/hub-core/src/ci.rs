//! The CI runners board: each runner running a job (an idle or off one has no row; the
//! Machines page keeps its state) and the jobs waiting, each with the runners that can take it. Both surfaces draw this one answer (the TUI's Infra
//! `ci` section and agent-web's), and `fleet-bench` reads `pool_match` through `hub ci`, so
//! there is one copy of the label join. It judges from the runner-exporter series `infra`
//! already read and asks Prometheus for nothing.
//!
//! A job runs only on a runner holding all its labels, compared without case (GitHub does the
//! same). A queued job no online runner can take is `Queued::missing`, the labels none holds:
//! the board draws it red, so a label standing in for a place (2026-11-10: `lan`) shows at a
//! glance instead of as an hour of queue.
//!
//! An ephemeral pool (an ARC scale set, the KEDA forgejo-runner job) registers no runner until a
//! job starts a pod, and GitHub lists that pod's runner with no labels, so a pool's labels come
//! from the exporter's `ci_runner_pool` row (`Pool`) and it holds them like a runner (ar-5477).

use crate::display::Shown;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;

use crate::home::Level;
use crate::infra::Infra;
use crate::jobpods::{Booked, Pending, Units};
use crate::links::{Kind, Link};
use crate::prom::Series;
use crate::table::{Row, Val};

mod github_hosted;
use github_hosted::hosted;

mod glance_words;
mod rows;

mod placing;
use placing::*;

mod pools;

mod trees;
pub use pools::*;
pub(crate) use trees::tree_end;
use trees::waiting_pods;

mod pool_match;
pub use github_hosted::{hosted_running, hosted_unread, Hosted};
pub use pool_match::*;

mod build;
mod day;
mod glance;
mod unity;
mod waiting;
mod work;
pub use build::*;
pub use day::*;
pub use glance::*;
pub use unity::*;
pub use waiting::*;
pub use work::*;

/// A running job past this is amber whatever its usual: playground `ci.md` calls a gate that
/// runs past about an hour a bug to fix, not a wait.
const LONG_RUN_SECS: i64 = 3600;

/// Labels every runner and job carries, left out of NEEDS: they say where, not what.
const COMMON: &[&str] = &["self-hosted", "linux"];
pub use agent_core::prom::HOSTED;

/// One row of the runners table: a job running on a runner, or a local gate.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Slot {
    pub host: String,
    /// The runner's slot number; `-` for a local gate.
    pub slot: String,
    /// The kind of job a busy slot runs, in the pool names `cc:pool_*` use (`ci_runner_job`'s
    /// kind); `gates` for a local gate.
    pub pool: String,
    /// Always `busy`: the table lists a runner only while it runs a job.
    pub state: String,
    pub job: String,
    pub repo: String,
    pub pr: String,
    pub branch: String,
    /// Seconds the job has run.
    pub ran: Option<i64>,
    /// The workflow's usual job time over the last day (the exporter's median).
    pub usual: Option<i64>,
    /// Past its usual p90, or past `LONG_RUN_SECS`.
    pub late: bool,
    /// Its runner is a CI job pod (an ARC runner), which `jobpods` counts on its node.
    #[serde(skip)]
    pub pod: bool,
    /// The scale set or ScaledJob that ran it (`jobpods::kind_of`): its pod's, else the scale set
    /// its runner's name says (`arc_set`), else empty (a fixed slot, a local gate).
    pub set: String,
}

/// A host that can take a job, and whether a slot is free there now.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Fit {
    /// The machine, or for an ephemeral pool its name (`arc-org-light`).
    pub host: String,
    /// `idle` or `busy` (`now_of`), or `POOL_FIT`: an ephemeral pool
    /// that starts a pod for it.
    pub state: String,
}

/// A `Fit`'s state for an ephemeral pool: its host is the pool's name, which is no machine.
pub const POOL_FIT: &str = "pool";

/// One group of waiting jobs: the same workflow of a repo and kind, over every run waiting on it
/// (135 shards of one workflow are one row, hc-1018's ask: the queue reads by workflow, not by
/// shard).
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Queued {
    /// The workflow (the job's own name when the exporter reports no workflow).
    pub job: String,
    /// The pool the exporter files it under: its kind.
    pub pool: String,
    pub repo: String,
    /// The repo's owner, from the job's URL; empty when the URL says none.
    pub owner: String,
    /// `github` or `forgejo`: which forge's pools may take it.
    pub forge: String,
    /// The pull request or branch every job in the group shares; empty once `runs` differ.
    pub pr: String,
    pub branch: String,
    /// How many runs the group's jobs belong to.
    pub runs: u32,
    pub n: u32,
    /// Seconds the oldest has waited.
    pub wait: i64,
    /// The labels it needs, less `COMMON`: runner labels, no words.
    #[serde(rename = "needs")]
    pub labels: Vec<String>,
    /// Hosts with an online runner holding every label, and the pools holding them, free ones
    /// first. Empty: nobody can.
    pub can: Vec<Fit>,
    /// The labels no online runner or pool holds, when nobody can take it.
    pub missing: Vec<String>,
    /// No online runner can take it: a label none of them holds, or no one runner holding all. A hosted
    /// job is stuck only when it asks for a label GitHub's runners do not name.
    pub stuck: bool,
    /// GitHub runs it on its own runners (the exporter's `hosted="true"`), so none of ours can
    /// take it and none need to.
    pub hosted: bool,
    /// Where it starts first (`starts`' slot), else the first host that can take it; `HOSTED`
    /// for a job GitHub runs on its own runners.
    pub at: String,
    /// Seconds until a fitting slot frees: 0 with one idle, else the soonest busy one's usual
    /// time (the exporter median, `Slot::usual`) less what it has run. None: no fitting slot
    /// has a usual time, so nobody can say.
    pub starts: Option<i64>,
}

impl Queued {
    /// The red line for a job nobody can take.
    pub fn problem(&self) -> String {
        let what = if self.repo.is_empty() {
            self.job.clone()
        } else {
            format!("{} ({})", self.job, self.repo)
        };
        let has = if self.missing.is_empty() {
            "no one online runner holds all of them".to_string()
        } else {
            format!("no online runner holds {}", self.missing.join(", "))
        };
        format!("{what} needs [{}]: {has}", self.labels.join(", "))
    }
}

#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Ci {
    pub hosts: u32,
    /// Each fixed slot once (`slots_by_host`), summed over the machines. Job pods have no slot:
    /// their jobs count in `glance.busy` and the machine rows (`jobpods`).
    pub slots: u32,
    /// The fixed slots running a job; job pods count in `glance.busy`.
    pub busy: u32,
    pub queued: u32,
    pub oldest: i64,
    pub rows: Vec<Slot>,
    pub queue: Vec<Queued>,
    /// The last day's local Unity gate failures as a linked count: the jobs ledger holds them
    /// (`jobs::unity_failed_line`), so `infra::gather` sets it and `build` leaves it None.
    pub local: Option<crate::count_line::CountLine>,
    /// One red line per kind of job no online runner can take (`Queued::problem`), oldest first,
    /// with the count of waiting jobs when more than one. Both surfaces draw these as they are.
    pub red: Vec<Shown>,
    /// The view every CI surface opens on (`glance`), filled once the machines are built.
    pub glance: Glance,
    /// CI runs and local Unity gates that finished since local midnight: the Runners "CI runs
    /// finished today" tiles, counted here so the browser draws them and adds nothing.
    pub day: Day,
}

impl Ci {
    fn red_lines(&self) -> Vec<String> {
        let mut by: Vec<(String, u32)> = vec![];
        for q in self.problems() {
            let line = q.problem();
            match by.iter_mut().find(|(l, _)| *l == line) {
                Some(e) => e.1 += q.n,
                None => by.push((line, q.n)),
            }
        }
        by.into_iter()
            .map(|(l, n)| if n > 1 { format!("{l} ({n} jobs)") } else { l })
            .collect()
    }

    /// The jobs no online runner can take, oldest first.
    pub fn problems(&self) -> Vec<&Queued> {
        let mut p: Vec<&Queued> = self.queue.iter().filter(|q| q.stuck).collect();
        p.sort_by_key(|q| std::cmp::Reverse(q.wait));
        p
    }
}

/// The run a job belongs to: its URL up to `/job/`, else its pull request or branch.
fn run_of(s: &Series) -> String {
    match s.label("url").split_once("/job/") {
        Some((run, _)) => run.to_string(),
        None if !s.label("url").is_empty() => s.label("url").to_string(),
        None => format!("{}|{}", s.label("pr"), s.label("branch")),
    }
}

/// What the waiting jobs of one group share, or empty when they differ.
fn shared<'a>(vals: impl Iterator<Item = &'a str>) -> String {
    let set: BTreeSet<&str> = vals.collect();
    match set.len() {
        1 => set.into_iter().next().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// Waiting jobs grouped by repo, workflow and kind (`Queued`), oldest first. A stuck run (queued
/// with no jobs) is RED NOW's, so it cannot pass for the queue's age.
/// A job's labels less `COMMON`, as it names them.
fn needs_of(labels: &str) -> Vec<String> {
    labels
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty() && !COMMON.contains(&l.to_lowercase().as_str()))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests;
