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

/// A running job past this is amber whatever its usual: playground `ci.md` calls a gate that
/// runs past about an hour a bug to fix, not a wait.
const LONG_RUN_SECS: i64 = 3600;

/// Labels every runner and job carries, left out of NEEDS: they say where, not what.
const COMMON: &[&str] = &["self-hosted", "linux"];
pub use agent_core::prom::HOSTED;

/// Waiting groups the glance names under NEXT.
const NEXT: usize = 5;

/// Waiting runs the glance lists, oldest first; the rest are a count (`Glance::waiting_more`).
const WAIT_RUNS: usize = 8;

/// A window an hour long, in seconds: `done_1h` is jobs per this.
const HOUR_SECS: f64 = 3600.0;

/// The prefix of the Unity scale sets (`arc-unity-test`); the rest of the name is its group.
const UNITY_SETS: &str = "arc-unity-";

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

/// CI runs and local Unity gate runs finished since local midnight. A run that ended neither
/// passed, failed nor was cancelled (skipped, neutral) is in no field; `pass` is passed of
/// passed and failed (a cancel is neither), None with none of either.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Day {
    /// Passed, failed and cancelled CI runs.
    pub runs: u32,
    pub pass: Option<f64>,
    pub failed_main: u32,
    pub failed_branch: u32,
    pub cancelled: u32,
    /// `cancelled` of `runs` (here `runs` counts the cancels), to four places like `hub ci pass`,
    /// shown beside `pass`, which leaves a cancel out: None with no run. The hourly series has no
    /// startup failure, so a day's `bad` is `failure` and `timed_out` only.
    pub cancelled_share: Option<f64>,
    pub local: u32,
    pub local_pass: Option<f64>,
    /// Whether either hourly series answered; false reads "No hourly data yet".
    pub read: bool,
}

/// `Day` from the two hourly series (`github_runs_by_hour`, `fleet_local_gate_by_hour`), each
/// row's `hour` label the epoch second its hour began; only hours from `midnight` count.
pub fn day(infra: &Infra, midnight: i64) -> Day {
    let rows = |name: &str| -> Vec<(&Series, u32)> {
        infra
            .get(name)
            .iter()
            .filter(|s| s.label("hour").parse::<i64>().is_ok_and(|h| h >= midnight))
            .map(|s| (s, s.value.unwrap_or(0.0).max(0.0).round() as u32))
            .collect()
    };
    let (ci, local) = (rows("hourly"), rows("local_hourly"));
    let sum = |v: &[(&Series, u32)], keep: &dyn Fn(&Series) -> bool| {
        v.iter()
            .filter(|(s, _)| keep(s))
            .map(|(_, n)| n)
            .sum::<u32>()
    };
    let conc = |c: &'static str| move |s: &Series| s.label("conclusion") == c;
    let ok = sum(&ci, &conc("success"));
    let bad_of = |scope: Option<&str>| {
        sum(&ci, &|s| {
            matches!(s.label("conclusion"), "failure" | "timed_out")
                && scope.is_none_or(|sc| s.label("scope") == sc)
        })
    };
    let (bad, cancelled) = (bad_of(None), sum(&ci, &conc("cancelled")));
    let (lok, lbad) = (
        sum(&local, &|s| s.label("result") == "pass"),
        sum(&local, &|s| s.label("result") != "pass"),
    );
    let share = |ok: u32, bad: u32| (ok + bad > 0).then(|| f64::from(ok) / f64::from(ok + bad));
    Day {
        runs: ok + bad + cancelled,
        pass: share(ok, bad),
        failed_main: bad_of(Some("main")),
        failed_branch: bad_of(Some("branch")),
        cancelled,
        cancelled_share: (ok + bad + cancelled > 0)
            .then(|| (f64::from(cancelled) / f64::from(ok + bad + cancelled) * 1e4).round() / 1e4),
        local: lok + lbad,
        local_pass: share(lok, lbad),
        read: !infra.get("hourly").is_empty() || !infra.get("local_hourly").is_empty(),
    }
}

/// One kind of CI job: unity, unity-build, light, heavy, personal, forgejo, macos or gates (the
/// local Unity gates), with its jobs running, its queue and its last day. A job on GitHub's own
/// runners counts in its kind.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct JobKind {
    pub kind: String,
    pub running: Option<f64>,
    pub waiting: Option<f64>,
    /// Seconds the oldest waiting job has waited.
    pub oldest: Option<f64>,
    /// Finished in the last hour and five hours (`Pool::done_1h`).
    pub done_1h: Option<f64>,
    pub done_5h: Option<f64>,
    pub done: Option<f64>,
    /// Seconds one of its finished jobs usually runs (`Pool::usual`).
    pub usual: Option<f64>,
    pub pass: Option<f64>,
}

/// One CI machine: the CPU and memory every pod placed there requests against allocatable, its
/// real CPU use,
/// the jobs running on it by kind, the oldest waiting job that fits it, and its load.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Host {
    pub host: String,
    /// `Machine::state`: `up`, or `NotReady`, `quarantined`, `cordoned` for a node that takes no job.
    pub state: String,
    /// Jobs running there (`Machine::busy`).
    pub busy: u32,
    /// What every pod placed there requests (`Machine::booked`): job pods, the build-slot hold and
    /// other namespaces' pods. None for a machine that is no CI node (an
    /// old Unity slot host until hc-954).
    pub booked: Option<Booked>,
    /// Its CPU busy share (`Machine::cpu`).
    pub cpu: Option<f64>,
    /// What runs there, one line per run (`work_by_host`).
    pub work: Vec<Work>,
    /// The oldest waiting job that fits it (`Machine::next`).
    pub next: Option<Next>,
    /// 1-minute load per core (`Machine::load` over `cores`); the chip paints the row red past
    /// its hot ratio. None when either reading is missing.
    pub load: Option<f64>,
}

/// The oldest waiting job a machine can take (`next_by_host`): the same label join that says
/// where a queued job starts.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Next {
    pub job: String,
    pub repo: String,
    /// Jobs waiting in the group, and the seconds its oldest has waited.
    pub n: u32,
    pub wait: i64,
}

impl Next {
    /// `Multi game (playground) 21m`: the job, its repo and how long it has waited.
    pub fn line(&self, dur: impl Fn(i64) -> String) -> String {
        let what = if self.repo.is_empty() {
            self.job.clone()
        } else {
            format!("{} ({})", self.job, self.repo)
        };
        format!("{what} {}", dur(self.wait))
    }
}

/// Runners down on one machine, by state.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Down {
    pub host: String,
    pub state: String,
    pub n: u32,
}

/// A job running past `LONG_RUN_SECS`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Long {
    /// `ms-a2 Multi game#2210`.
    pub what: crate::display::Shown,
    pub ran: i64,
}

/// Jobs of one run on one machine: the same scale set, repo, PR or branch and job, a matrix's
/// shards folded (`fast tier (unit 11/24)` is `fast tier`, unit, of 24).
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Work {
    /// `Slot::set`, else the kind of job (`Slot::pool`: `unity-build`, `gates`).
    pub set: String,
    pub repo: String,
    pub pr: String,
    pub branch: String,
    pub job: String,
    /// The matrix word (`unit`, `integ`) and its shard count, when the job name carries `i/N`.
    pub unit: String,
    pub of: Option<u32>,
    /// Jobs running, the longest one's seconds, and the workflow's usual (`Slot::usual`).
    pub n: u32,
    pub ran: Option<i64>,
    pub usual: Option<i64>,
}

/// `fast tier (unit 11/24)` -> (`fast tier`, `unit`, 24); `Tests shard 2/3` -> (`Tests shard`,
/// ``, 3); a name with no `i/N` is itself.
fn matrix(job: &str) -> (String, String, Option<u32>) {
    let inner = job.strip_suffix(')').unwrap_or(job);
    let Some((head, last)) = inner.rsplit_once(' ') else {
        return (job.into(), String::new(), None);
    };
    let of = last
        .split_once('/')
        .filter(|(i, _)| i.parse::<u32>().is_ok())
        .and_then(|(_, n)| n.parse::<u32>().ok());
    let Some(of) = of else {
        return (job.into(), String::new(), None);
    };
    match head.rsplit_once(" (").filter(|_| inner.len() < job.len()) {
        Some((base, word)) => (base.trim().into(), word.trim().into(), Some(of)),
        None => (head.trim().into(), String::new(), Some(of)),
    }
}

/// What runs on each machine, one `Work` per scale set, repo, ref and job, the most jobs first.
pub fn work_by_host<'a>(rows: impl IntoIterator<Item = &'a Slot>) -> BTreeMap<String, Vec<Work>> {
    let mut by: BTreeMap<String, Vec<Work>> = BTreeMap::new();
    for r in rows.into_iter().filter(|r| r.state == "busy") {
        // `job_name`'s "-" is a runner that names no job: no word, never a job called "-".
        let (job, unit, of) = matrix(if r.job == "-" { "" } else { &r.job });
        let set = if r.set.is_empty() { &r.pool } else { &r.set };
        let list = by.entry(r.host.clone()).or_default();
        let same = |w: &&mut Work| {
            (&w.set, &w.repo, &w.pr, &w.branch, &w.job, &w.unit, w.of)
                == (set, &r.repo, &r.pr, &r.branch, &job, &unit, of)
        };
        match list.iter_mut().find(same) {
            Some(w) => {
                w.n += 1;
                w.ran = w.ran.max(r.ran);
                w.usual = w.usual.or(r.usual);
            }
            None => list.push(Work {
                set: set.clone(),
                repo: r.repo.clone(),
                pr: r.pr.clone(),
                branch: r.branch.clone(),
                job,
                unit,
                of,
                n: 1,
                ran: r.ran,
                usual: r.usual,
            }),
        }
    }
    for list in by.values_mut() {
        list.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.repo.cmp(&b.repo)));
    }
    by
}

/// The names of the runners that report a job running (a busy runner, or one with a job kind): a
/// pod of that name has a job.
pub fn busy_runners(infra: &Infra) -> HashSet<&str> {
    let busy = infra
        .get("runners")
        .iter()
        .filter(|s| s.label("state") == "running")
        .map(|s| s.label("name"));
    let kinded = infra.get("job_kind").iter().map(|s| s.label("runner"));
    busy.chain(kinded).collect()
}

/// A job pod placed and running whose runner reports no job yet, as a `starting` row on its node,
/// so a machine's work names what books it before the job does (`jobpods::running_by_node`'s
/// `[starting]`). A Forgejo pod is none: it polls for a job and registers no runner, so it is
/// starting never, and `Glance::idle` counts it.
fn starting(infra: &Infra) -> Vec<Slot> {
    let busy = busy_runners(infra);
    infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && !p.node.is_empty())
        .filter(|p| p.kind != crate::jobpods::FORGEJO_POD)
        .filter(|p| !busy.contains(p.pod.as_str()))
        .map(|p| Slot {
            host: p.node.clone(),
            set: p.kind.clone(),
            state: "busy".into(),
            job: "starting".into(),
            ..Default::default()
        })
        .collect()
}

/// The warm-tree resource each Unity scale set's pod requests (home-config
/// `apps/actions-runner-controller/unity-scale-sets.yaml`): test pods take a `unity-tree`, build
/// and wide pods share the `unity-build-tree`s. Matched by the end of the name kube-state-metrics
/// gives it (`<domain>_unity_tree`), so the lab's domain stays out of this public repo. A set not
/// listed requests no tree, so its maxRunners is its ceiling.
const UNITY_TREES: &[(&str, &str, &str)] = &[
    ("test", "_unity_tree", "trees"),
    ("build", "_unity_build_tree", "build trees"),
    ("wide", "_unity_build_tree", "build trees"),
];

/// The Unity pool now: each Unity scale set's jobs running, and what it can really run. A set
/// runs at most its maxRunners (`ci_runner_pool`'s value) and at most the warm trees its pods
/// request (`unity_trees`, the CI nodes' allocatable trees); sets on one tree resource share
/// those trees. So the pool's ceiling is the trees, never the maxRunners summed (2026-12-02:
/// "11 of 20 max" while 10 test trees and 4 build trees could run 14).
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Unity {
    pub running: u32,
    /// What the pool can run at once: per tree resource the lower of its sets' maxRunners and its
    /// trees, summed. None while the trees are unread: maxRunners alone is not the ceiling.
    pub ceiling: Option<u32>,
    pub sets: Vec<UnitySet>,
    /// The pool worded once, for the surfaces that only draw it.
    pub line: Shown,
}

/// One Unity scale set: `test`, `build`, `wide`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct UnitySet {
    #[serde(rename = "name")]
    pub set: String,
    pub running: u32,
    /// Its maxRunners.
    pub max: u32,
    /// The end of the tree resource name its pods request (`UNITY_TREES`), none for a set that
    /// requests none.
    pub tree: Option<&'static str>,
}

/// One tree resource and the sets that share it, for the ceiling and the line.
struct TreeGroup<'a> {
    word: &'static str,
    sets: Vec<&'a UnitySet>,
    /// The trees the nodes offer; None when unread, or for sets that request no tree.
    trees: Option<u32>,
}

impl TreeGroup<'_> {
    fn max(&self) -> u32 {
        self.sets.iter().map(|s| s.max).sum()
    }
    fn running(&self) -> u32 {
        self.sets.iter().map(|s| s.running).sum()
    }
    fn ceiling(&self) -> Option<u32> {
        match (self.sets[0].tree, self.trees) {
            (None, _) => Some(self.max()),
            (Some(_), Some(t)) => Some(t.min(self.max())),
            (Some(_), None) => None,
        }
    }
    /// `test 10/10 trees (maxRunners 12)`, `build+wide 1/4 build trees`, `test 10/- trees unread`.
    fn line(&self) -> String {
        let names: Vec<&str> = self.sets.iter().map(|s| s.set.as_str()).collect();
        let head = format!("{} {}", names.join("+"), self.running());
        match self.ceiling() {
            None => format!("{head}/- {} unread (maxRunners {})", self.word, self.max()),
            Some(c) if self.sets[0].tree.is_none() => format!("{head}/{c} max"),
            Some(c) if c == self.max() => format!("{head}/{c} {}", self.word),
            Some(c) => format!("{head}/{c} {} (maxRunners {})", self.word, self.max()),
        }
    }
}

/// The Unity pool now (`Unity`), None with no Unity scale set.
fn unity(infra: &Infra) -> Option<Unity> {
    let mut sets: Vec<UnitySet> = infra
        .get("pools")
        .iter()
        .filter_map(|s| {
            let name = s.label("name");
            let group = name.strip_prefix(UNITY_SETS)?;
            Some(UnitySet {
                set: group.into(),
                running: infra.ci.rows.iter().filter(|r| r.set == name).count() as u32,
                max: s.value.unwrap_or(0.0).max(0.0) as u32,
                tree: UNITY_TREES.iter().find(|t| t.0 == group).map(|t| t.1),
            })
        })
        .collect();
    if sets.is_empty() {
        return None;
    }
    sets.sort_by(|a, b| a.set.cmp(&b.set));
    Some(Unity::of(sets, |end| unity_trees(infra, end)))
}

/// The trees the CI nodes offer of the tree resource whose name ends `end`. None when the read
/// failed or returned no series for it: no node reporting a resource is not zero trees, and
/// reading it as zero would show a ceiling the pool does not have.
fn unity_trees(infra: &Infra, end: &str) -> Option<u32> {
    if infra.unread.iter().any(|(n, _)| *n == "unity_trees") {
        return None;
    }
    let v: Vec<f64> = infra
        .get("unity_trees")
        .iter()
        .filter(|s| s.label("resource").ends_with(end))
        .filter_map(|s| s.value)
        .collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>().max(0.0) as u32)
}

impl Unity {
    /// The pool of these sets, given the trees each tree resource offers (`unity_trees`).
    fn of(sets: Vec<UnitySet>, trees: impl Fn(&str) -> Option<u32>) -> Unity {
        let groups = TreeGroup::of(&sets, trees);
        let ceiling = groups.iter().map(TreeGroup::ceiling).sum::<Option<u32>>();
        let lines: Vec<String> = groups.iter().map(TreeGroup::line).collect();
        let running = sets.iter().map(|s| s.running).sum();
        let line = format!(
            "Unity {running} running of {}: {}",
            ceiling.map_or("-".into(), |c| c.to_string()),
            lines.join(", ")
        );
        Unity {
            running,
            ceiling,
            sets,
            line: Shown::note(&line),
        }
    }
}

impl<'a> TreeGroup<'a> {
    /// The sets grouped by the tree resource they share, in their order; a set that requests no
    /// tree is a group of its own.
    fn of(sets: &'a [UnitySet], trees: impl Fn(&str) -> Option<u32>) -> Vec<TreeGroup<'a>> {
        let mut groups: Vec<TreeGroup> = Vec::new();
        for s in sets {
            match groups
                .iter_mut()
                .find(|g| s.tree.is_some() && g.sets[0].tree == s.tree)
            {
                Some(g) => g.sets.push(s),
                None => groups.push(TreeGroup {
                    word: UNITY_TREES
                        .iter()
                        .find(|t| Some(t.1) == s.tree)
                        .map_or("max", |t| t.2),
                    sets: vec![s],
                    trees: s.tree.and_then(&trees),
                }),
            }
        }
        groups
    }
}

/// A part of the ci domain's status (`cc:component_status{domain="ci"}`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Part {
    /// The component label of `cc:component_status`.
    #[serde(rename = "name")]
    pub component: String,
    pub level: Level,
}

/// What CI is doing at a glance, the same on the waybar hover (`hub ci --json`), the Infra
/// tab's CI head and agent-web's: the ci status, the jobs running, what they book of the CI
/// nodes, the queue and the pods waiting for room, the last day, one row per job kind and per CI
/// machine, and the runners down.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Glance {
    /// `cc:domain_status{domain="ci"}`: the whole domain, queue waits and pass rate too. The
    /// System health strip and agent-web's CI RUNNING tile read it (ar-5013); the phone's CI row
    /// reads `alert`.
    pub level: Level,
    /// The one CI alert: Red while a runner is down (`Infra::runners_down`) or a queued job has
    /// no online runner that can take it (`Ci::red`), Nodata with no runner read, else Ok. Queue
    /// depth, drain and pass rate are information, never this.
    pub alert: Level,
    /// Runners up (`Infra::runners_up`) of the roster: up plus the ones down.
    pub up: u32,
    pub expected: u32,
    pub parts: Vec<Part>,
    /// `Infra::feed`: why runner rows may be missing.
    pub feed: Option<Shown>,
    /// `Infra::unread`: a GitHub read failed, so `busy` and `queued` are not counts; a one-line
    /// surface (the waybar) prints this in their place.
    pub unread: Option<Shown>,
    /// Jobs running now: the Job kinds rows' `running` summed, so the head and the table agree.
    pub busy: u32,
    /// The first waiting groups (`Ci::queue`, oldest first), with where and about when each
    /// starts: the hover's NEXT.
    pub next: Vec<Queued>,
    /// Waiting jobs over every kind: the sum of the Job kinds rows, so the head and the table agree.
    pub queued: u32,
    pub oldest: Option<f64>,
    /// Jobs finished in the last day, and their pass share weighed by each kind's count.
    pub done: u32,
    /// Jobs finished in the last hour and five hours, summed over the kinds that report the
    /// window; None until one does, so a head never prints a 0 for a window nobody measured.
    pub done_1h: Option<u32>,
    pub done_5h: Option<u32>,
    /// Passed of passed and failed in the last hour and five hours, each kind's
    /// (`Pool::pass_1h`) weighed by its count in the window, as `pass` is over the day.
    pub pass_1h: Option<f64>,
    pub pass_5h: Option<f64>,
    pub pass: Option<f64>,
    pub kinds: Vec<JobKind>,
    /// Every CI node, and any other machine running a job, the most booked first.
    pub machines: Vec<Host>,
    pub down: Vec<Down>,
    pub long: Vec<Long>,
    /// The CI pool in units over the CI machine rows (`jobpods::units`): total, taken by kind,
    /// free and real use, with the words every surface prints. None with no CI node read.
    pub units: Option<Units>,
    /// Job pods no node has taken, by kind, size and tree (`jobpods::pending`).
    pub pending: Vec<Pending>,
    /// Workflow runs running and waiting on GitHub (`runs`); None until the exporter reports them.
    pub runs: Option<Runs>,
    /// When the queue drains at the last hour's pace (`drain`); None with nothing waiting.
    pub drain: Option<Drain>,
    /// Cores the CI nodes use of the cores they have: the real CPU beside `units`' booked.
    pub cpu: Option<Cpu>,
    /// Forgejo pods polling for a job (`idle`): booked, running no job, and no `starting` pod.
    pub idle: Option<u32>,
    /// The runs waiting, oldest first (`waiting_runs`), and how many more there are than listed.
    pub waiting: Vec<WaitRun>,
    pub waiting_more: u32,
    /// The Unity pool's jobs running of what its trees let it run (`unity`).
    pub unity: Option<Unity>,
    /// GitHub's own runners' jobs running now, by repo (`hosted`).
    pub hosted: Vec<Hosted>,
    /// The head line and the waiting line, worded once (`head`, `pending_line`) for the
    /// surfaces that only draw them: agent-web reads these, never rebuilds them.
    pub head: Shown,
    /// The head's first figures (`line`), short enough for one row of a phone.
    pub line: Shown,
    pub pending_line: Option<Shown>,
}

impl Glance {
    /// The ci level, `feed` (the pods and GitHub line) and `unread` (the bar's words), before
    /// `glance` fills the counts.
    fn begin(infra: &Infra, v: &HashMap<String, f64>) -> Glance {
        Glance {
            level: Level::of(v.get("cc:domain_status/ci").copied()),
            feed: infra.ci_feed().map(|f| Shown::note(&f)),
            unread: infra.unread().map(|u| Shown::note(&u)),
            ..Default::default()
        }
    }

    /// `waiting for a tree: arc-unity-test (10/10 trees taken); waiting for room: arc-org-light x3
    /// (1.69 cpu 1.2G each)`, each clause only when a pod waits that way; None when every pod
    /// has a node.
    pub fn pending_line(&self) -> Option<String> {
        let (tree, room): (Vec<&Pending>, Vec<&Pending>) =
            self.pending.iter().partition(|p| p.trees.is_some());
        let clause = |head: &str, rows: Vec<&Pending>| {
            (!rows.is_empty()).then(|| {
                let p: Vec<String> = rows.iter().map(|p| p.line()).collect();
                format!("{head}: {}", p.join(", "))
            })
        };
        let clauses: Vec<String> = [
            clause("waiting for a tree", tree),
            clause("waiting for room", room),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!clauses.is_empty()).then(|| clauses.join("; "))
    }

    /// `12/12`: runners up of the roster, `-/-` with no runner read (never a zero standing in).
    pub fn up_line(&self) -> String {
        if self.expected == 0 {
            return "-/-".into();
        }
        format!("{}/{}", self.up, self.expected)
    }

    /// `73 running, 145 waiting (oldest 3m), 19/19 runners up`: jobs and runners, what agent-web
    /// draws over the CI POOL block and the tables that hold the rest of `head`.
    pub fn line(&self, dur: impl Fn(i64) -> String) -> String {
        let oldest = self
            .oldest
            .filter(|_| self.queued > 0)
            .map_or(String::new(), |o| format!(" (oldest {})", dur(o as i64)));
        format!(
            "{} running, {} waiting{oldest}, {} runners up",
            self.busy,
            self.queued,
            self.up_line()
        )
    }

    /// `4 running, 23 queued (oldest 21m), taken 72.4/108 units (67%), 12/12 runners up, 6 done 1h, 80 done 5h,
    /// 759 done 24h, 91% passed`: jobs running and waiting, the pool's units taken (`Units`),
    /// then runner liveness.
    pub fn head(&self, dur: impl Fn(i64) -> String) -> String {
        let mut s = match self.runs {
            Some(r) => format!(
                "{} jobs running, {} runs ({} jobs) waiting",
                self.busy, r.waiting, self.queued
            ),
            None => format!("{} running, {} queued", self.busy, self.queued),
        };
        if let Some(o) = self.oldest.filter(|_| self.queued > 0) {
            s += &format!(" (oldest {})", dur(o as i64));
        }
        if let Some(d) = &self.drain {
            s += &match (d.secs, &d.why) {
                (Some(t), _) => format!(
                    ", drains in ~{} at {} jobs/h ({} last)",
                    dur(t),
                    d.per_hour,
                    d.pool
                ),
                (None, why) => format!(
                    ", drain - ({})",
                    why.as_ref().map_or("no pace", Shown::full)
                ),
            };
        }
        if let Some(c) = &self.cpu {
            s += &format!(", CPU used {}", c.line());
        }
        if let Some(u) = &self.units {
            s += &format!(", {}", u.brief);
        }
        s += &format!(", {} runners up", self.up_line());
        for (n, p, w) in [
            (self.done_1h, self.pass_1h, "1h"),
            (self.done_5h, self.pass_5h, "5h"),
        ] {
            if let Some(n) = n {
                s += &format!(", {n} done {w}");
                if let Some(p) = p {
                    s += &format!(" ({:.0}% passed)", p * 100.0);
                }
            }
        }
        if self.done > 0 {
            s += &format!(", {} done 24h", self.done);
            if let Some(p) = self.pass {
                s += &format!(", {:.0}% passed", p * 100.0);
            }
        }
        s
    }
}

/// Workflow runs on GitHub, the exporter's own count over every repo (`github_actions_runs`), so
/// it holds past the job lists' reach.
#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct Runs {
    pub running: u32,
    pub waiting: u32,
}

/// When the queue drains: each pool's jobs waiting over the jobs it finished in the last hour, the
/// longest of them. `secs` is None when a pool with a queue finished nothing in the hour, and `why` says so,
/// never a guess.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Drain {
    pub secs: Option<i64>,
    /// Jobs per hour the pool that drains last finished in the last hour (all queued pools when none has a pace).
    pub per_hour: u32,
    /// The pool that drains last, whose pace `per_hour` is; empty when no pool has a pace.
    pub pool: String,
    pub why: Option<Shown>,
}

/// CPU the CI nodes use of the cores they have, from the node readings (`Machine::cpu`, `cores`).
#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct Cpu {
    pub used: f64,
    pub cores: f64,
}

impl Cpu {
    /// `91/144 cores (63%)`.
    pub fn line(&self) -> String {
        format!(
            "{:.0}/{:.0} cores ({:.0}%)",
            self.used,
            self.cores,
            self.used / self.cores * 100.0
        )
    }
}

/// One run with jobs waiting, as the waiting series name it: its PR or branch, its title, the jobs
/// of it waiting and running now, and how long its oldest job has waited.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct WaitRun {
    pub repo: String,
    pub pr: String,
    pub branch: String,
    pub title: crate::display::Shown,
    /// Jobs of the run waiting for a runner.
    pub jobs: u32,
    /// Jobs of the same PR running now.
    pub running: u32,
    pub wait: i64,
}

/// With the CI job pods unread (`Infra::pods_unread`), an ARC runner keeps the exporter's host
/// (unknown, arc, arc-<set>): its jobs go on one last row that says so, never a machine of that
/// name, and no machine shows a taken cell nor the pool its units, which other namespaces' pods
/// alone would make read near empty.
fn unread_rows(infra: &Infra, g: &mut Glance) {
    if infra.pods_unread().is_none() {
        return;
    }
    g.units = None;
    let mut cluster = Host {
        host: "cluster (pods unread)".into(),
        state: "up".into(),
        ..Default::default()
    };
    g.machines.retain_mut(|h| {
        h.booked = None;
        if !crate::infra::ephemeral_host(&h.host) {
            return true;
        }
        cluster.busy += h.busy;
        cluster.work.append(&mut h.work);
        false
    });
    if cluster.busy > 0 || !cluster.work.is_empty() {
        g.machines.push(cluster);
    }
}

/// The glance, from the board `infra` has built (`Infra::derive`): its machines and pools.
/// Jobs running by the machine rows (GitHub's own runners are one, `HOSTED`) and the local
/// gates: the head's count when a kind cannot read its own.
fn machine_busy(infra: &Infra) -> u32 {
    let gates = infra
        .pools
        .iter()
        .find(|p| p.pool == crate::machines::LOCAL_POOL)
        .and_then(|p| p.running)
        .unwrap_or(0.0) as u32;
    infra.machines.iter().map(|m| m.busy).sum::<u32>() + gates
}

pub fn glance(infra: &Infra) -> Glance {
    let v = infra.cc_values();
    let mut g = Glance::begin(infra, &v);
    for s in infra.get("cc") {
        if s.label("__name__") == "cc:component_status" && s.label("domain") == "ci" {
            g.parts.push(Part {
                component: s.label("component").into(),
                level: Level::of(s.value),
            });
        }
    }
    g.parts.sort_by(|a, b| a.component.cmp(&b.component));
    for p in &infra.pools {
        g.queued += p.waiting.unwrap_or(0.0) as u32;
        if let Some(o) = p.oldest.filter(|_| p.waiting.unwrap_or(0.0) > 0.0) {
            g.oldest = Some(g.oldest.map_or(o, |x| x.max(o)));
        }
        let done = p.done.unwrap_or(0.0);
        g.done += done as u32;
        g.kinds.push(JobKind {
            kind: p.pool.clone(),
            running: p.running,
            waiting: p.waiting,
            oldest: p.oldest,
            done_1h: p.done_1h,
            done_5h: p.done_5h,
            done: p.done,
            usual: p.usual,
            pass: p.pass,
        });
    }
    let window = |f: fn(&crate::machines::Pool) -> Option<f64>| {
        let n: Vec<f64> = infra.pools.iter().filter_map(f).collect();
        (!n.is_empty()).then(|| n.iter().sum::<f64>() as u32)
    };
    (g.done_1h, g.done_5h) = (window(|p| p.done_1h), window(|p| p.done_5h));
    // One running count: the kinds' own, so the head can never differ from the table under it.
    // A kind that cannot read its jobs (pods running and no `job_kind` read) leaves the machine
    // rows' own count, beside the local gates, so the head never reads 0 over rows that show jobs.
    g.busy = if infra.pools.iter().any(|p| p.running.is_none()) {
        machine_busy(infra)
    } else {
        infra.pools.iter().filter_map(|p| p.running).sum::<f64>() as u32
    };
    type Read = fn(&crate::machines::Pool) -> Option<f64>;
    let pass_in = |done: Read, pass: Read| {
        let (mut passed, mut ran) = (0.0, 0.0);
        for (d, r) in infra.pools.iter().filter_map(|p| done(p).zip(pass(p))) {
            passed += r * d;
            ran += d;
        }
        (ran > 0.0).then(|| passed / ran)
    };
    g.pass = pass_in(|p| p.done, |p| p.pass);
    g.pass_1h = pass_in(|p| p.done_1h, |p| p.pass_1h);
    g.pass_5h = pass_in(|p| p.done_5h, |p| p.pass_5h);
    g.pending = waiting_pods(infra);
    let alias = infra.aliases();
    let mut work = work_by_host(infra.ci.rows.iter().chain(&starting(infra)));
    let mut ci_nodes: BTreeMap<String, Booked> = BTreeMap::new();
    // Busy cores and cores over the CI nodes; None once one has no reading.
    let (mut real, mut cores) = (Some(0.0), Some(0.0));
    for m in &infra.machines {
        if m.booked.is_none() && m.busy + m.slots == 0 && m.running.is_empty() {
            continue;
        }
        if let Some(b) = m.booked.filter(Booked::on_ci) {
            ci_nodes.insert(m.host.clone(), b);
            real = real.zip(m.cpu.zip(m.cores)).map(|(r, (c, n))| r + c * n);
            cores = cores.zip(m.cores).map(|(t, n)| t + n);
        }
        g.machines.push(Host {
            host: m.host.clone(),
            state: m.state.clone(),
            busy: m.busy,
            booked: m.booked,
            cpu: m.cpu,
            work: github_hosted::work_of(&mut work, infra, &m.host),
            next: m.next.clone(),
            load: m
                .load
                .zip(m.cores)
                .filter(|(_, c)| *c > 0.0)
                .map(|(l, c)| l / c),
        });
    }
    let share = |h: &Host| h.booked.map_or(-1.0, |b| b.share());
    g.machines.sort_by(|a, b| {
        share(b)
            .total_cmp(&share(a))
            .then_with(|| b.busy.cmp(&a.busy))
            .then_with(|| a.host.cmp(&b.host))
    });
    g.units = crate::jobpods::units(&ci_nodes, &infra.pods, real);
    g.cpu = real
        .zip(cores)
        .filter(|(_, n)| !ci_nodes.is_empty() && *n > 0.0)
        .map(|(used, cores)| Cpu { used, cores });
    unread_rows(infra, &mut g);
    if g.units.is_none() {
        g.cpu = None;
    }
    g.runs = runs(infra);
    g.drain = drain(infra);
    g.idle = idle(infra);
    (g.waiting, g.waiting_more) = waiting_runs(infra, &infra.ci.rows);
    g.next = infra.ci.queue.iter().take(NEXT).cloned().collect();
    let mut down: BTreeMap<(String, String), u32> = BTreeMap::new();
    for s in &infra.down {
        *down
            .entry((
                crate::infra::host(&alias, s.label("host")),
                s.label("state").into(),
            ))
            .or_default() += 1;
    }
    g.down = down
        .into_iter()
        .map(|((host, state), n)| Down { host, state, n })
        .collect();
    g.up = infra.runners_up();
    g.expected = g.up + infra.down.len() as u32;
    g.alert = if !infra.down.is_empty() || !infra.ci.red.is_empty() {
        Level::Red
    } else if g.expected == 0 {
        Level::Nodata
    } else {
        Level::Ok
    };
    g.long = long_runs(infra);
    g.unity = unity(infra);
    g.hosted = hosted(infra);
    let dur = |s: i64| agent_core::fmt::dur_secs(s as f64);
    g.head = Shown::note(&g.head(dur));
    g.line = Shown::note(&g.line(dur));
    g.pending_line = g.pending_line().map(|l| Shown::note(&l));
    g
}

/// The busy runs past `LONG_RUN_SECS`, the longest first.
fn long_runs(infra: &Infra) -> Vec<Long> {
    let mut long: Vec<Long> = infra
        .ci
        .rows
        .iter()
        .filter(|r| r.state == "busy" && r.ran.is_some_and(|t| t > LONG_RUN_SECS))
        .map(|r| Long {
            what: Shown::note(
                &[r.host.as_str(), r.job.as_str(), &r.reference()]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            ran: r.ran.unwrap_or(0),
        })
        .collect();
    long.sort_by_key(|a| std::cmp::Reverse(a.ran));
    long
}

/// The pool the exporter files Forgejo jobs under.
pub const FORGEJO_POOL: &str = "forgejo";

/// The Forgejo pool's jobs running now (`github_pool_jobs_running`), None until it reports.
pub fn forgejo_running(infra: &Infra) -> Option<u32> {
    let rows: Vec<&Series> = infra
        .get("pool_running")
        .iter()
        .filter(|s| s.label("pool") == FORGEJO_POOL)
        .collect();
    (!rows.is_empty()).then(|| rows.iter().filter_map(|s| s.value).sum::<f64>() as u32)
}

/// Forgejo pods running with no job: the pods the cluster runs less the jobs Forgejo says run.
/// None while either is unread, so a pod is never called idle on a guess.
fn idle(infra: &Infra) -> Option<u32> {
    let busy = forgejo_running(infra)?;
    let pods = infra
        .pods
        .iter()
        .filter(|p| p.running && !p.reserved && p.kind == crate::jobpods::FORGEJO_POD)
        .count() as u32;
    Some(pods.saturating_sub(busy))
}

/// GitHub's runs running and waiting, summed over repos (`github_actions_runs`).
fn runs(infra: &Infra) -> Option<Runs> {
    let rows = infra.get("runs");
    if rows.is_empty() {
        return None;
    }
    let of = |status: &str| {
        rows.iter()
            .filter(|s| s.label("status") == status)
            .filter_map(|s| s.value)
            .sum::<f64>() as u32
    };
    Some(Runs {
        running: of("in_progress"),
        waiting: of("queued"),
    })
}

/// When the queue drains: each kind's waiting jobs over what it finished in the last hour, the
/// longest of them, since the kinds drain side by side. A kind with a queue and no job finished
/// in the hour has no pace, so the whole answer says so rather than leave it out. A pool switched
/// off (`Pool::off`) never drains, so it is left out.
fn drain(infra: &Infra) -> Option<Drain> {
    let queued: Vec<&crate::machines::Pool> = infra
        .pools
        .iter()
        .filter(|p| p.waiting.is_some_and(|w| w > 0.0) && !p.off())
        .collect();
    if queued.is_empty() {
        return None;
    }
    let per_hour = queued.iter().filter_map(|p| p.done_1h).sum::<f64>() as u32;
    let named = |pace: fn(Option<f64>) -> bool| -> Vec<&str> {
        queued
            .iter()
            .filter(|p| pace(p.done_1h))
            .map(|p| p.pool.as_str())
            .collect()
    };
    let (unread, none) = (
        named(|d| d.is_none()),
        named(|d| d.is_some_and(|d| d <= 0.0)),
    );
    if !unread.is_empty() || !none.is_empty() {
        let mut why = vec![];
        if !unread.is_empty() {
            why.push(format!("1h rate unread for {}", unread.join(", ")));
        }
        if !none.is_empty() {
            why.push(format!("no {} job done in 1h", none.join(", ")));
        }
        return Some(Drain {
            secs: None,
            per_hour,
            pool: String::new(),
            why: Some(Shown::note(&why.join("; "))),
        });
    }
    // The pool that drains last sets the ETA, and its pace is the rate shown beside it.
    let (secs, per_hour, pool) = queued
        .iter()
        .filter_map(|p| {
            Some((
                p.waiting? / p.done_1h? * HOUR_SECS,
                p.done_1h?,
                p.pool.as_str(),
            ))
        })
        .fold((0.0, 0.0, ""), |a, b| if b.0 > a.0 { b } else { a });
    Some(Drain {
        secs: Some(secs as i64),
        per_hour: per_hour as u32,
        pool: pool.into(),
        why: None,
    })
}

/// The runs with jobs waiting, oldest first, each with its jobs waiting and the jobs of its PR
/// running, the first `WAIT_RUNS` and the count of the rest. A stuck run is RED NOW's, as in
/// `queue`.
fn waiting_runs(infra: &Infra, running: &[Slot]) -> (Vec<WaitRun>, u32) {
    let mut by: BTreeMap<String, WaitRun> = BTreeMap::new();
    for s in infra
        .get("waiting")
        .iter()
        .filter(|s| s.label("stuck") != "true")
    {
        let wait = s.value.map_or(0, |v| v as i64);
        let r = by.entry(run_of(s)).or_insert_with(|| WaitRun {
            repo: s.label("repo").into(),
            pr: s.label("pr").into(),
            branch: s.label("branch").into(),
            title: Shown::title(s.label("title")),
            ..Default::default()
        });
        r.jobs += 1;
        r.wait = r.wait.max(wait);
    }
    let mut out: Vec<WaitRun> = by.into_values().collect();
    for r in &mut out {
        r.running = running
            .iter()
            .filter(|j| {
                j.repo == r.repo
                    && if r.pr.is_empty() {
                        j.pr.is_empty() && !r.branch.is_empty() && j.branch == r.branch
                    } else {
                        j.pr == r.pr
                    }
            })
            .count() as u32;
    }
    out.sort_by(|a, b| {
        b.wait
            .cmp(&a.wait)
            .then_with(|| a.repo.cmp(&b.repo))
            .then_with(|| a.pr.cmp(&b.pr))
    });
    let more = out.len().saturating_sub(WAIT_RUNS) as u32;
    out.truncate(WAIT_RUNS);
    (out, more)
}

/// Each machine's busy and slots, each physical slot once: a running runner, or an idle one. A
/// local gate is no runner, so it is no slot. An ARC runner is its job pod, no slot: `jobpods`
/// counts it on its node.
pub fn slots_by_host(infra: &Infra) -> BTreeMap<String, (u32, u32)> {
    let mut by: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for r in runners(infra) {
        if infra.pod(r.s.label("name")).is_some() {
            continue;
        }
        let e = by.entry(r.host.clone()).or_default();
        match now_of(&r) {
            "busy" => *e = (e.0 + 1, e.1 + 1),
            "idle" => e.1 += 1,
            _ => {}
        }
    }
    by
}

/// Jobs by what they are, `[kind] repo`, as lines the most first: `[unity] playground x2`.
pub fn job_lines(jobs: BTreeMap<String, u32>) -> Vec<String> {
    let mut jobs: Vec<(String, u32)> = jobs.into_iter().collect();
    jobs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    jobs.into_iter()
        .map(|(w, n)| if n > 1 { format!("{w} x{n}") } else { w })
        .collect()
}

/// The jobs running on each machine, each by kind and repo, the most of a kind first:
/// `[arc-org-light] x3, [unity] unity-core-playground`. A job pod is its scale set
/// (`jobpods::running_by_node`, by the kind of job it runs); a running fixed slot says the kind
/// of job it runs (`Slot::pool`), `job` when that is not known. Only running jobs: an idle slot
/// says nothing, and the runners table keeps each slot's state.
pub fn running_by_host(infra: &Infra) -> BTreeMap<String, Vec<String>> {
    let mut by = crate::jobpods::running_by_node(&infra.pods, &infra.job_kinds());
    for r in infra.ci.rows.iter().filter(|r| r.state == "busy" && !r.pod) {
        let kind = if r.pool.is_empty() { "job" } else { &r.pool };
        let what = if r.repo.is_empty() {
            format!("[{kind}]")
        } else {
            format!("[{kind}] {}", r.repo)
        };
        *by.entry(r.host.clone())
            .or_default()
            .entry(what)
            .or_default() += 1;
    }
    by.into_iter()
        .map(|(h, jobs)| (h, job_lines(jobs)))
        .collect()
}

/// The oldest waiting job each machine can take: the queue (oldest first) joined to the hosts
/// its labels fit (`Queued::can`, `fits`), the same subset rule GitHub uses to hand a job to a
/// runner. A job no runner can take (`stuck`) fits nowhere and is on no machine's row, and a
/// pool fit (`POOL_FIT`) is none either: keyed by the pool's name it made a machine with no
/// reading, a Health `no data` row (ar-6935, `arc-org-light`).
pub fn next_by_host(infra: &Infra) -> BTreeMap<String, Next> {
    let mut by: BTreeMap<String, Next> = BTreeMap::new();
    for q in &infra.ci.queue {
        for f in q.can.iter().filter(|f| f.state != POOL_FIT) {
            by.entry(f.host.clone()).or_insert_with(|| Next {
                job: q.job.clone(),
                repo: q.repo.clone(),
                n: q.n,
                wait: q.wait,
            });
        }
    }
    by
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

/// A runner's slot number: the digits after its last `-` or `/`, else its name less the host.
fn slot_of(name: &str, host: &str) -> String {
    let tail = name.rsplit(['-', '/']).next().unwrap_or(name);
    if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
        tail.to_string()
    } else {
        name.strip_prefix(host)
            .map(|s| s.trim_start_matches('-'))
            .filter(|s| !s.is_empty())
            .unwrap_or(name)
            .to_string()
    }
}

/// The usual job time per (pool, workflow) from the exporter's day of finished jobs, as
/// (median, p90).
fn usual(infra: &Infra) -> HashMap<(String, String), (i64, Option<i64>)> {
    let mut by: HashMap<(String, String), (Option<i64>, Option<i64>)> = HashMap::new();
    for s in infra.get("job_usual") {
        let Some(v) = s.value.map(|v| v as i64) else {
            continue;
        };
        let e = by
            .entry((s.label("pool").into(), s.label("workflow").into()))
            .or_default();
        match s.label("quantile") {
            "0.5" => e.0 = Some(v),
            "0.9" => e.1 = Some(v),
            _ => {}
        }
    }
    by.into_iter()
        .filter_map(|(k, (m, p))| Some((k, (m?, p))))
        .collect()
}

/// A busy runner's usual job time: its job's kind and workflow in `usual`, none while the kind is
/// not known.
fn usual_of(
    usual: &HashMap<(String, String), (i64, Option<i64>)>,
    r: &Runner,
) -> Option<(i64, Option<i64>)> {
    usual
        .get(&(r.kind?.into(), r.s.label("workflow").into()))
        .copied()
}

fn job_name(s: &Series) -> String {
    ["job_name", "workflow"]
        .into_iter()
        .map(|k| s.label(k))
        .find(|v| !v.is_empty())
        .unwrap_or("-")
        .to_string()
}

pub fn build(infra: &Infra) -> Ci {
    let all = runners(infra);
    let sets = pools(infra);
    let usual = usual(infra);
    let alias = infra.aliases();
    let mut ci = Ci::default();
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    let mut rows: Vec<Slot> = vec![];
    for r in &all {
        let s = r.s;
        let host = r.host.clone();
        hosts.insert(host.clone());
        // A runner with no job has no row: the machine rows say what is booked.
        if now_of(r) != "busy" {
            continue;
        }
        let ran = s.value.map(|v| v as i64).filter(|v| *v > 0);
        let u = usual_of(&usual, r);
        let title = s.label("title");
        let pod = infra.pod(s.label("name"));
        rows.push(Slot {
            host,
            slot: slot_of(s.label("name"), s.label("host")),
            pool: r.kind.unwrap_or_default().into(),
            state: "busy".into(),
            job: job_name(s),
            repo: s.label("repo").into(),
            pr: s.label("pr").into(),
            branch: if !title.is_empty() && title != s.label("workflow") {
                title.into()
            } else {
                s.label("branch").into()
            },
            ran,
            usual: u.map(|u| u.0),
            late: ran
                .is_some_and(|t| t > LONG_RUN_SECS || u.and_then(|u| u.1).is_some_and(|p| t > p)),
            pod: pod.is_some(),
            set: pod
                .map(|p| p.kind.clone())
                .or_else(|| arc_set(&sets, s.label("name")))
                .unwrap_or_default(),
        });
    }
    // A machine that is not a runner runs its gates locally: one busy row each, no slot number.
    for g in infra.get("gates") {
        let host = crate::infra::host(&alias, g.label("host"));
        hosts.insert(host.clone());
        let repo = match g.label("repo") {
            "" => g.label("worktree"),
            r => r,
        };
        let branch = g.label("branch");
        let pr = infra
            .get("runners")
            .iter()
            .chain(infra.get("waiting"))
            .find(|s| {
                s.label("repo") == repo && s.label("branch") == branch && !s.label("pr").is_empty()
            })
            .map_or("", |s| s.label("pr"));
        let ran = g.value.map(|v| v as i64).filter(|v| *v > 0);
        rows.push(Slot {
            host,
            slot: "-".into(),
            pool: crate::machines::LOCAL_POOL.into(),
            state: "busy".into(),
            job: format!("{} (local)", g.label("platform")),
            repo: repo.into(),
            pr: pr.into(),
            branch: branch.into(),
            ran,
            late: ran.is_some_and(|t| t > LONG_RUN_SECS),
            ..Default::default()
        });
    }
    // Busy hosts first, then by name; on a host the longest job first.
    let busy_on = |h: &str| {
        rows.iter()
            .filter(|r| r.host == h && r.state == "busy")
            .count()
    };
    let host_rank: HashMap<String, usize> = hosts.iter().map(|h| (h.clone(), busy_on(h))).collect();
    rows.sort_by(|a, b| {
        host_rank[&b.host]
            .cmp(&host_rank[&a.host])
            .then_with(|| a.host.cmp(&b.host))
            .then_with(|| a.pool.cmp(&b.pool))
            .then_with(|| b.ran.cmp(&a.ran))
            .then_with(|| a.slot.cmp(&b.slot))
    });
    for (b, s) in slots_by_host(infra).into_values() {
        ci.busy += b;
        ci.slots += s;
    }
    ci.hosts = hosts.len() as u32;
    ci.rows = rows;
    ci.queue = queue(infra, &all);
    ci.queued = ci.queue.iter().map(|q| q.n).sum();
    ci.oldest = ci.queue.iter().map(|q| q.wait).max().unwrap_or(0);
    ci.red = Shown::notes(ci.red_lines());
    ci.day = day(infra, crate::text::local_day_start(infra.at as i64));
    ci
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
