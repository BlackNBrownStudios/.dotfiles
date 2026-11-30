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

/// A running job past this is amber whatever its usual: playground `ci.md` calls a gate that
/// runs past about an hour a bug to fix, not a wait.
const LONG_RUN_SECS: i64 = 3600;

/// Labels every runner and job carries, left out of NEEDS: they say where, not what.
const COMMON: &[&str] = &["self-hosted", "linux"];
/// The machine GitHub's own runners are in the CI tables: a place a job runs, never a kind. The
/// exporter files a job there under the kind it would have on ours, with `hosted="true"`.
pub const HOSTED: &str = "github-hosted";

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
    /// `idle` or `busy` (`now_of`), or `pool`: an ephemeral pool
    /// that starts a pod for it.
    pub state: String,
}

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
    /// The labels it needs, less `COMMON`.
    pub needs: Vec<String>,
    /// Hosts with an online runner holding every label, and the pools holding them, free ones
    /// first. Empty: nobody can.
    pub can: Vec<Fit>,
    /// The labels no online runner or pool holds, when nobody can take it.
    pub missing: Vec<String>,
    /// No online runner can take it: a label none of them holds, or no one runner holding all.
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
        format!("{what} needs [{}]: {has}", self.needs.join(", "))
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
    /// The last day's local Unity gate failures, one row per branch and platform, newest first.
    pub local: Vec<LocalFail>,
    /// One red line per kind of job no online runner can take (`Queued::problem`), oldest first,
    /// with the count of waiting jobs when more than one. Both surfaces draw these as they are.
    pub red: Vec<String>,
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
        .filter(|p| !busy.contains(p.name.as_str()))
        .map(|p| Slot {
            host: p.node.clone(),
            set: p.kind.clone(),
            state: "busy".into(),
            job: "starting".into(),
            ..Default::default()
        })
        .collect()
}

/// The Unity pool now: each Unity scale set's jobs running of its maxRunners (`ci_runner_pool`'s
/// value), the fixed build slots (`*-unity-pool-*`, until hc-1009 retires them) in `build`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Unity {
    pub running: u32,
    pub max: u32,
    pub sets: Vec<UnitySet>,
}

/// One Unity group: `test`, `build` (its scale set and the fixed slots), `wide`.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct UnitySet {
    pub name: String,
    pub running: u32,
    pub max: u32,
}

/// The Unity pool now (`Unity`), None with no Unity scale set and no fixed build slot.
fn unity(infra: &Infra) -> Option<Unity> {
    let mut sets: Vec<UnitySet> = infra
        .get("pools")
        .iter()
        .filter_map(|s| {
            let name = s.label("name");
            let group = name.strip_prefix(UNITY_SETS)?;
            Some(UnitySet {
                name: group.into(),
                running: infra.ci.rows.iter().filter(|r| r.set == name).count() as u32,
                max: s.value.unwrap_or(0.0).max(0.0) as u32,
            })
        })
        .collect();
    let fixed: Vec<&'static str> = runners(infra)
        .iter()
        .filter(|r| infra.pod(r.s.label("name")).is_none())
        .filter(|r| r.labels.iter().any(|l| l == "unity-build"))
        .map(now_of)
        .filter(|st| matches!(*st, "busy" | "idle"))
        .collect();
    if !fixed.is_empty() {
        if !sets.iter().any(|s| s.name == "build") {
            sets.push(UnitySet {
                name: "build".into(),
                ..Default::default()
            });
        }
        let build = sets.iter_mut().find(|s| s.name == "build").unwrap();
        build.max += fixed.len() as u32;
        build.running += fixed.iter().filter(|st| **st == "busy").count() as u32;
    }
    if sets.is_empty() {
        return None;
    }
    sets.sort_by(|a, b| a.name.cmp(&b.name));
    Some(Unity {
        running: sets.iter().map(|s| s.running).sum(),
        max: sets.iter().map(|s| s.max).sum(),
        sets,
    })
}

/// GitHub's own runners running jobs of one repo.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Hosted {
    pub repo: String,
    pub n: u32,
}

/// The jobs GitHub's own runners run now over every repo (`github_hosted_jobs_running`), which no
/// machine row holds, so the head adds them. The series keeps only repos above 0, so none read is 0.
pub fn hosted_running(infra: &Infra) -> u32 {
    hosted(infra).iter().map(|h| h.n).sum()
}

/// GitHub's own runners running jobs now, by repo, the most first.
fn hosted(infra: &Infra) -> Vec<Hosted> {
    let mut out: Vec<Hosted> = infra
        .get("hosted")
        .iter()
        .map(|s| Hosted {
            repo: s.label("repo").into(),
            n: s.value.unwrap_or(0.0).max(0.0).round() as u32,
        })
        .collect();
    out.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.repo.cmp(&b.repo)));
    out
}

/// A part of the ci domain's status (`cc:component_status{domain="ci"}`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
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
    pub feed: Option<String>,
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
    /// Job pods no node has room for, by kind and size (`jobpods::pending`).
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
    /// The Unity pool's jobs running of its most (`unity`).
    pub unity: Option<Unity>,
    /// GitHub's own runners' jobs running now, by repo (`hosted`).
    pub hosted: Vec<Hosted>,
    /// The head line and the waiting-for-room line, worded once (`head`, `pending_line`) for the
    /// surfaces that only draw them: agent-web reads these, never rebuilds them.
    pub head: String,
    pub pending_line: Option<String>,
}

impl Glance {
    /// `waiting for room: arc-org-light x3 (1.69 cpu 1.2G each)`; None when every pod has a node.
    pub fn pending_line(&self) -> Option<String> {
        (!self.pending.is_empty()).then(|| {
            let p: Vec<String> = self.pending.iter().map(Pending::line).collect();
            format!("waiting for room: {}", p.join(", "))
        })
    }

    /// `12/12`: runners up of the roster, `-/-` with no runner read (never a zero standing in).
    pub fn up_line(&self) -> String {
        if self.expected == 0 {
            return "-/-".into();
        }
        format!("{}/{}", self.up, self.expected)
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
                (None, why) => format!(", drain - ({})", why.as_deref().unwrap_or("no pace")),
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
    pub why: Option<String>,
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
pub fn glance(infra: &Infra) -> Glance {
    let v = infra.cc_values();
    let mut g = Glance {
        level: Level::of(v.get("cc:domain_status/ci").copied()),
        feed: infra.ci_feed(),
        ..Default::default()
    };
    for s in infra.get("cc") {
        if s.label("__name__") == "cc:component_status" && s.label("domain") == "ci" {
            g.parts.push(Part {
                name: s.label("component").into(),
                level: Level::of(s.value),
            });
        }
    }
    g.parts.sort_by(|a, b| a.name.cmp(&b.name));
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
        let gates = infra
            .pools
            .iter()
            .find(|p| p.pool == crate::machines::LOCAL_POOL)
            .and_then(|p| p.running)
            .unwrap_or(0.0) as u32;
        infra.machines.iter().map(|m| m.busy).sum::<u32>() + gates + hosted_running(infra)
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
    g.pending = crate::jobpods::pending(&infra.pods);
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
            work: work.remove(&m.host).unwrap_or_default(),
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
    g.head = g.head(|s| crate::display::fmt::dur_secs(s as f64));
    g.pending_line = g.pending_line();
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
/// in the hour has no pace, so the whole answer says so rather than leave it out.
fn drain(infra: &Infra) -> Option<Drain> {
    let queued: Vec<&crate::machines::Pool> = infra
        .pools
        .iter()
        .filter(|p| p.waiting.is_some_and(|w| w > 0.0))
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
            why: Some(why.join("; ")),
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
        .map(|(h, jobs)| {
            let mut jobs: Vec<(String, u32)> = jobs.into_iter().collect();
            jobs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            (
                h,
                jobs.into_iter()
                    .map(|(w, n)| if n > 1 { format!("{w} x{n}") } else { w })
                    .collect(),
            )
        })
        .collect()
}

/// The oldest waiting job each machine can take: the queue (oldest first) joined to the hosts
/// its labels fit (`Queued::can`, `fits`), the same subset rule GitHub uses to hand a job to a
/// runner. A job no runner can take (`stuck`) fits nowhere and is on no machine's row.
pub fn next_by_host(infra: &Infra) -> BTreeMap<String, Next> {
    let mut by: BTreeMap<String, Next> = BTreeMap::new();
    for q in &infra.ci.queue {
        for f in &q.can {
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

/// The scale set an ARC runner's name says, `<scale set>-runner-<id>` split as `jobpods::kind_of`
/// splits its pod's owner, when that is a scale set the exporter reports. None for a fixed slot.
fn arc_set(pools: &[Pool], runner: &str) -> Option<String> {
    let set = crate::jobpods::kind_of("EphemeralRunner", runner, runner);
    pools.iter().any(|p| p.name == set).then_some(set)
}

/// An ephemeral pool's runner GitHub still lists after its job pod is gone (finished, deleted):
/// the exporter files it under a host that is no machine (`unknown`, `arc-org`), it runs nothing
/// and sits on no node, so it has no row, no slot and takes no job (2026-11-27: 6 rows with host
/// unknown, 3 of them with no job). Read only when the job pods were read at all, an idle
/// cluster with no pod included.
fn gone(infra: &Infra, pools: &[Pool], name: &str) -> bool {
    infra.instant.contains_key("job_pods")
        && infra.pod(name).is_none()
        && pools
            .iter()
            .any(|p| !p.name.is_empty() && name.starts_with(p.name))
}

/// The names of the runners `gone` says have no pod, for the machine rows.
pub fn gone_runners(infra: &Infra) -> HashSet<String> {
    let pools = pools(infra);
    infra
        .get("runners")
        .iter()
        .map(|s| s.label("name"))
        .filter(|n| gone(infra, &pools, n))
        .map(String::from)
        .collect()
}

/// A runner as the exporter reports it, one per name.
struct Runner<'a> {
    s: &'a Series,
    /// Its machine's one name (`Infra::aliases`): the runner label can be the node's hostname.
    host: String,
    labels: Vec<String>,
    /// The kind of job it runs while busy (`Infra::job_kinds`). Its runner row has no pool: an
    /// agnostic slot takes every kind, so only `ci_runner_job` says which one it runs.
    kind: Option<&'a str>,
}

fn lower(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect()
}

fn holds(have: &[String], need: &[String]) -> bool {
    need.iter().all(|x| have.contains(x))
}

/// An ephemeral runner pool, the exporter's `ci_runner_pool` row: an ARC scale set or the KEDA
/// forgejo-runner job.
struct Pool<'a> {
    name: &'a str,
    forge: &'a str,
    /// `org` (every repo of its owner), or the `owner/repo` of a repo-scoped scale set.
    scope: &'a str,
    labels: Vec<String>,
}

impl Pool<'_> {
    /// Whether it may take a job of this forge (empty reads github, on either side) in this
    /// repo of this owner. A repo-scoped pool matches the repo's owner and name; with no owner
    /// known (a waiting row with no URL) it matches by the short name alone.
    ///
    /// An org-scoped set holds the runners of an organisation, and the pool row names no
    /// organisation. A personal account has none: its repos each get a scale set of their own
    /// (`owned`: the owner has a repo-scoped pool), so an org set never takes its jobs
    /// (2026-11-27: `arc-org-light` was named for `.dotfiles` jobs it cannot take).
    fn serves(&self, forge: &str, owner: &str, repo: &str, owned: bool) -> bool {
        if github(self.forge) != github(forge) {
            return false;
        }
        if self.scope == "org" {
            return !owned;
        }
        let (own, name) = self.scope.split_once('/').unwrap_or(("", self.scope));
        name.eq_ignore_ascii_case(repo) && (owner.is_empty() || own.eq_ignore_ascii_case(owner))
    }
}

fn github(f: &str) -> &str {
    if f.is_empty() {
        "github"
    } else {
        f
    }
}

/// The pools that may take a job of this forge in this repo of this owner.
fn serving<'p>(pools: &'p [Pool<'p>], forge: &str, owner: &str, repo: &str) -> Vec<&'p Pool<'p>> {
    let owned = !owner.is_empty()
        && pools.iter().any(|p| {
            github(p.forge) == github(forge)
                && p.scope
                    .split_once('/')
                    .is_some_and(|(o, _)| o.eq_ignore_ascii_case(owner))
        });
    pools
        .iter()
        .filter(|p| p.serves(forge, owner, repo, owned))
        .collect()
}

/// The owner in a job's URL (`https://github.com/<owner>/<repo>/actions/...`), else empty.
fn owner_of(url: &str) -> &str {
    url.split_once("://")
        .and_then(|(_, rest)| rest.split('/').nth(1))
        .unwrap_or_default()
}

fn pools(infra: &Infra) -> Vec<Pool<'_>> {
    infra
        .get("pools")
        .iter()
        .map(|s| Pool {
            name: s.label("name"),
            forge: s.label("forge"),
            scope: s.label("scope"),
            labels: lower(s.label("labels")),
        })
        .collect()
}

/// One row per runner name, a running one winning when two exporter pods disagree during a
/// rollout.
fn runners(infra: &Infra) -> Vec<Runner<'_>> {
    let alias = infra.aliases();
    let kinds = infra.job_kinds();
    let pools = pools(infra);
    let mut by: BTreeMap<&str, &Series> = BTreeMap::new();
    for s in infra.get("runners") {
        if gone(infra, &pools, s.label("name")) {
            continue;
        }
        let e = by.entry(s.label("name")).or_insert(s);
        if s.label("state") == "running" && e.label("state") != "running" {
            *e = s;
        }
    }
    by.into_iter()
        .map(|(n, s)| Runner {
            s,
            host: infra.runner_host(&alias, s),
            labels: lower(s.label("labels")),
            kind: kinds.get(n).copied(),
        })
        .collect()
}

/// A runner's state now, as every CI table says it: `busy`, `idle` or `off`; an offline runner
/// is down (`Infra::runners_down`).
fn now_of(r: &Runner) -> &'static str {
    match r.s.label("state") {
        "running" => "busy",
        "idle" => "idle",
        _ => "off",
    }
}

/// One runner on its machine now, once per name: what a machine page's slots list.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct RunnerNow {
    pub name: String,
    /// Its machine's one name (`Infra::aliases`).
    pub host: String,
    /// As `now_of` says it.
    pub state: String,
    /// The job it runs (`repo / job`), else empty.
    pub job: String,
}

/// Every runner now, by name.
pub fn runners_now(infra: &Infra) -> Vec<RunnerNow> {
    runners(infra)
        .iter()
        .map(|r| {
            let state = now_of(r);
            let job = match (state, r.s.label("repo")) {
                ("busy", "") => job_name(r.s),
                ("busy", repo) => format!("{repo} / {}", job_name(r.s)),
                _ => String::new(),
            };
            RunnerNow {
                name: r.s.label("name").into(),
                host: r.host.clone(),
                state: state.into(),
                job,
            }
        })
        .collect()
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
    ci.red = ci.red_lines();
    ci.local = local(infra);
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
fn queue(infra: &Infra, all: &[Runner]) -> Vec<Queued> {
    let mut by: BTreeMap<[String; 7], (Queued, Vec<&Series>)> = BTreeMap::new();
    for s in infra.get("waiting") {
        if s.label("stuck") == "true" {
            continue;
        }
        let labels = lower(s.label("labels"));
        let wait = s.value.map_or(0, |v| v as i64);
        let group = ["workflow", "job_name"]
            .into_iter()
            .map(|k| s.label(k))
            .find(|v| !v.is_empty())
            .unwrap_or("-")
            .to_string();
        let (q, members) = by
            .entry([
                group.clone(),
                s.label("repo").into(),
                s.label("forge").into(),
                owner_of(s.label("url")).into(),
                s.label("pool").into(),
                s.label("hosted").into(),
                labels.join(","),
            ])
            .or_insert_with(|| {
                (
                    Queued {
                        job: group,
                        pool: s.label("pool").into(),
                        repo: s.label("repo").into(),
                        owner: owner_of(s.label("url")).into(),
                        forge: s.label("forge").into(),
                        hosted: s.label("hosted") == "true",
                        needs: s
                            .label("labels")
                            .split(',')
                            .map(str::trim)
                            .filter(|l| {
                                !l.is_empty() && !COMMON.contains(&l.to_lowercase().as_str())
                            })
                            .map(String::from)
                            .collect(),
                        ..Default::default()
                    },
                    vec![],
                )
            });
        q.n += 1;
        q.wait = q.wait.max(wait);
        members.push(s);
    }
    for (q, members) in by.values_mut() {
        q.runs = members
            .iter()
            .map(|s| run_of(s))
            .collect::<BTreeSet<_>>()
            .len() as u32;
        q.pr = shared(members.iter().map(|s| s.label("pr")));
        q.branch = shared(members.iter().map(|s| s.label("branch")));
    }
    let by: BTreeMap<[String; 7], Queued> = by.into_iter().map(|(k, (q, _))| (k, q)).collect();
    let online: Vec<&Runner> = all
        .iter()
        .filter(|r| matches!(r.s.label("state"), "running" | "idle"))
        .collect();
    let usual = usual(infra);
    let pools = pools(infra);
    let mut out: Vec<Queued> = by
        .into_iter()
        .map(|([.., labels], mut q)| {
            let need = lower(&labels);
            if q.hosted {
                q.at = HOSTED.into();
            } else if !need.is_empty() {
                q.can = fits(all, &serving(&pools, &q.forge, &q.owner, &q.repo), &need);
                (q.at, q.starts) = starts(all, &usual, &need);
                if q.at.is_empty() {
                    q.at = q.can.first().map(|f| f.host.clone()).unwrap_or_default();
                }
            }
            q
        })
        .collect();
    for q in &mut out {
        // GitHub's own runners are not ours to hold: a hosted job waits on GitHub, never stuck.
        q.stuck = !q.hosted && q.can.is_empty() && !q.needs.is_empty();
        if q.stuck {
            // The labels no online runner or pool of its own holds; empty when each is held but
            // never together.
            let mine = serving(&pools, &q.forge, &q.owner, &q.repo);
            q.missing = q
                .needs
                .iter()
                .filter(|n| {
                    let n = n.to_lowercase();
                    !online.iter().any(|r| r.labels.contains(&n))
                        && !mine.iter().any(|p| p.labels.contains(&n))
                })
                .cloned()
                .collect();
        }
    }
    out.sort_by(|a, b| b.wait.cmp(&a.wait).then_with(|| a.job.cmp(&b.job)));
    out
}

/// Where a job holding `need` starts first and in how many seconds: an idle fitting slot now,
/// else the busy fitting slot whose usual time less its run is least. Empty and None when no
/// fitting slot is idle or busy with a usual time.
fn starts(
    all: &[Runner],
    usual: &HashMap<(String, String), (i64, Option<i64>)>,
    need: &[String],
) -> (String, Option<i64>) {
    let mut best: Option<(i64, &str)> = None;
    for r in all.iter().filter(|r| holds(&r.labels, need)) {
        let left = match now_of(r) {
            "idle" => 0,
            "busy" => {
                let Some((median, _)) = usual_of(usual, r) else {
                    continue;
                };
                (median - r.s.value.map_or(0, |v| v as i64)).max(0)
            }
            _ => continue,
        };
        if best.is_none_or(|(b, h)| (left, r.host.as_str()) < (b, h)) {
            best = Some((left, r.host.as_str()));
        }
    }
    best.map_or((String::new(), None), |(t, h)| (h.to_string(), Some(t)))
}

/// The hosts with an online runner holding every label (`now_of`), and the pools that may take the job holding them (`pools`, state `pool`), after
/// an idle runner: a pool starts a pod once a node has room.
fn fits(all: &[Runner], pools: &[&Pool], need: &[String]) -> Vec<Fit> {
    let mut by: BTreeMap<&str, &str> = BTreeMap::new();
    let rank = |s: &str| {
        ["idle", "pool", "busy"]
            .iter()
            .position(|x| *x == s)
            .unwrap_or(9)
    };
    for r in all.iter().filter(|r| holds(&r.labels, need)) {
        let state = match now_of(r) {
            "off" => continue,
            s => s,
        };
        let e = by.entry(r.host.as_str()).or_insert(state);
        if rank(state) < rank(e) {
            *e = state;
        }
    }
    for p in pools.iter().filter(|p| holds(&p.labels, need)) {
        by.entry(p.name).or_insert("pool");
    }
    let mut out: Vec<Fit> = by
        .into_iter()
        .map(|(host, state)| Fit {
            host: host.into(),
            state: state.into(),
        })
        .collect();
    out.sort_by_key(|f| (rank(&f.state), f.host.clone()));
    out
}

/// The slots in one pool that can take the jobs it has long waited on.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct PoolMatch {
    pub pool: String,
    /// Runners running or idle, each once.
    pub slots: u32,
    pub busy: u32,
    /// Runners in any state: no slot because they are down reads differently from no runner
    /// with the labels.
    pub runners: u32,
    /// `<pool>/<label set> | <label set>`, each set sorted, as fleet-bench's finding names it.
    pub labels: String,
}

/// Per pool, the runners that can take the jobs waiting `min_wait` seconds or longer: a pool's
/// total busy/slots says nothing about a job that fits two of its ten runners (2026-11-05:
/// razer-laptop-unity-pool-1/2 were the only ones that matched while mac-studio slots sat idle).
/// Nothing when no job waits that long, or no runner is read: the finding then falls back to the
/// pool's own totals. A job an ephemeral pool of its own holds is left out: its labels match.
pub fn pool_match(infra: &Infra, min_wait: i64) -> Vec<PoolMatch> {
    let all = runners(infra);
    if all.is_empty() {
        return vec![];
    }
    let pools = pools(infra);
    let mut sets: BTreeMap<String, BTreeSet<Vec<String>>> = BTreeMap::new();
    for s in infra.get("waiting") {
        let mut labels = lower(s.label("labels"));
        labels.sort();
        if s.label("stuck") != "true"
            && s.value.is_some_and(|v| v as i64 >= min_wait)
            && !s.label("pool").is_empty()
            && s.label("hosted") != "true"
            && !labels.is_empty()
            && !serving(
                &pools,
                s.label("forge"),
                owner_of(s.label("url")),
                s.label("repo"),
            )
            .iter()
            .any(|p| holds(&p.labels, &labels))
        {
            sets.entry(s.label("pool").into())
                .or_default()
                .insert(labels);
        }
    }
    sets.into_iter()
        .map(|(pool, sets)| {
            let fit: Vec<&Runner> = all
                .iter()
                .filter(|r| sets.iter().any(|set| holds(&r.labels, set)))
                .collect();
            let slot = |r: &&&Runner| matches!(r.s.label("state"), "running" | "idle");
            PoolMatch {
                slots: fit.iter().filter(slot).count() as u32,
                busy: fit
                    .iter()
                    .filter(|r| r.s.label("state") == "running")
                    .count() as u32,
                runners: fit.len() as u32,
                labels: format!(
                    "{pool}/{}",
                    sets.iter()
                        .map(|s| s.join(","))
                        .collect::<Vec<_>>()
                        .join(" | ")
                ),
                pool,
            }
        })
        .collect()
}

/// `pool_match` as the tab-separated rows fleet-bench reads: metric, label, value.
pub fn pool_match_rows(infra: &Infra, min_wait: i64) -> String {
    pool_match(infra, min_wait)
        .iter()
        .flat_map(|m| {
            [
                format!("cc:pool_match_slots\t{}\t{}", m.pool, m.slots),
                format!("cc:pool_match_busy\t{}\t{}", m.pool, m.busy),
                format!("cc:pool_match_runners\t{}\t{}", m.pool, m.runners),
                format!("cc:pool_match_labels\t{}\t1", m.labels),
            ]
        })
        .map(|l| l + "\n")
        .collect()
}

/// A local Unity gate's failures (`fleet_local_gate_failed`) over the ledger's last day: GitHub's
/// runs are the Runs tab's, but a gate run on a workstation never reaches GitHub, so this is the
/// one place a red one shows.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct LocalFail {
    pub repo: String,
    pub branch: String,
    pub platform: String,
    pub result: String,
    pub n: u32,
    /// The start (unix seconds) of the last hour one failed in.
    pub last: i64,
}

/// The ledger counts per hour, so a day folds one branch's runs into one row: the newest first,
/// then the most.
fn local(infra: &Infra) -> Vec<LocalFail> {
    let mut by: BTreeMap<[String; 4], LocalFail> = BTreeMap::new();
    for s in infra.get("local_failed") {
        let key = ["repo", "branch", "platform", "result"].map(|k| s.label(k).to_string());
        let f = by.entry(key.clone()).or_insert_with(|| {
            let [repo, branch, platform, result] = key;
            LocalFail {
                repo,
                branch,
                platform,
                result,
                ..Default::default()
            }
        });
        f.n += s.value.unwrap_or(0.0).round().max(0.0) as u32;
        f.last = f.last.max(s.label("hour").parse().unwrap_or(0));
    }
    let mut out: Vec<LocalFail> = by.into_values().filter(|f| f.n > 0).collect();
    out.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| b.n.cmp(&a.n)));
    out
}

fn opt(v: Option<i64>) -> Val {
    v.map_or(Val::None, |n| Val::Num(n as f64))
}

/// What a job or slot runs for: `repo#pr`, else its branch, else its repo.
fn reference(repo: &str, pr: &str, branch: &str) -> String {
    if !pr.is_empty() {
        format!("{repo}#{pr}")
    } else if !branch.is_empty() {
        branch.to_string()
    } else {
        repo.to_string()
    }
}

impl Slot {
    pub fn reference(&self) -> String {
        reference(&self.repo, &self.pr, &self.branch)
    }
}

impl Queued {
    /// `repo#pr` or its branch when its runs share one, else how many runs it spans.
    pub fn reference(&self) -> String {
        if self.runs > 1 && self.pr.is_empty() && self.branch.is_empty() {
            return format!("{} runs", self.runs);
        }
        reference(&self.repo, &self.pr, &self.branch)
    }
}

/// The CI runners table on both surfaces: each runner with the job it runs, none without one.
impl Row for Slot {
    const COLUMNS: &'static [&'static str] = &[
        "host", "slot", "state", "pool", "ran", "usual", "job", "ref",
    ];
    const STATES: &'static [&'static str] = &["all", "busy", "late"];
    const FACETS: &'static [&'static str] = &["host", "pool"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "host";
    const GLANCE: &'static [&'static str] = &["state", "ran", "job"];

    fn val(&self, col: &str) -> Val {
        match col {
            "host" => Val::word(&self.host),
            "slot" => Val::word(&self.slot),
            "state" => Val::word(&self.state),
            "pool" => Val::word(&self.pool),
            "ran" => opt(self.ran),
            "usual" => opt(self.usual),
            "job" => Val::word(&self.job),
            "ref" => Val::word(&self.reference()),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "late" => self.late,
            s => self.state == s,
        }
    }
    fn rank(&self, col: &str) -> Val {
        match col {
            // `2-5` sorts by its first slot.
            "slot" => self
                .slot
                .split(['-', ','])
                .next()
                .and_then(|n| n.parse::<f64>().ok())
                .map_or_else(|| self.val(col), Val::Num),
            c => self.val(c),
        }
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "host" => Some(Link::to(Kind::Machine, &self.host)),
            "pool" if !self.pool.is_empty() => Some(Link::to(Kind::Pool, &self.pool)),
            _ => None,
        }
    }
}

/// The queued jobs on both surfaces: what each needs and the hosts that can take it, the ones no
/// online runner can take under `stuck`.
impl Row for Queued {
    const COLUMNS: &'static [&'static str] = &["job", "pool", "ref", "n", "wait", "needs", "can"];
    const STATES: &'static [&'static str] = &["all", "stuck", "free"];
    const FACETS: &'static [&'static str] = &["pool", "needs", "can"];
    const LEAD: &'static str = "job";
    const GLANCE: &'static [&'static str] = &["wait", "can"];
    const LEGEND: &'static [(&'static str, &'static str)] = crate::vocab::CI;

    fn val(&self, col: &str) -> Val {
        match col {
            "job" => Val::Text(self.job.clone()),
            "pool" => Val::word(&self.pool),
            "ref" => Val::Text(self.reference()),
            "n" => Val::Num(self.n as f64),
            "wait" => Val::Num(self.wait as f64),
            "needs" => Val::Text(self.needs.join(", ")),
            "can" if self.can.is_empty() => Val::None,
            "can" => Val::Text(
                self.can
                    .iter()
                    .map(|f| format!("{} {}", f.host, f.state))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            _ => Val::None,
        }
    }
    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "needs" => self.needs.iter().map(|n| Val::Text(n.clone())).collect(),
            "can" => self.can.iter().map(|f| Val::Text(f.host.clone())).collect(),
            c => vec![self.val(c)],
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "stuck" => self.stuck,
            "free" => self
                .can
                .iter()
                .any(|f| f.state == "idle" || f.state == "pool"),
            _ => false,
        }
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "pool" if !self.pool.is_empty() => Some(Link::to(Kind::Pool, &self.pool)),
            _ => None,
        }
    }
}

/// The local Unity failures on both surfaces, under Runners.
impl Row for LocalFail {
    const COLUMNS: &'static [&'static str] =
        &["last", "repo", "branch", "platform", "result", "failed"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["repo", "platform", "result"];
    const LEAD: &'static str = "branch";
    const GLANCE: &'static [&'static str] = &["last", "failed"];

    fn val(&self, col: &str) -> Val {
        match col {
            "last" => Val::Num(self.last as f64),
            "repo" => Val::Text(self.repo.clone()),
            "branch" => Val::Text(self.branch.clone()),
            "platform" => Val::Text(self.platform.clone()),
            "result" => Val::Text(self.result.clone()),
            "failed" => Val::Num(self.n as f64),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn series(rows: Vec<(Value, &str)>) -> Vec<Series> {
        let res: Vec<Value> = rows
            .into_iter()
            .map(|(m, v)| json!({"metric": m, "value": [0, v]}))
            .collect();
        crate::prom::flatten(&json!({"status": "success", "data": {"result": res}})).unwrap()
    }

    fn runner(
        host: &str,
        name: &str,
        state: &str,
        v: &'static str,
        labels: &str,
        kw: Value,
    ) -> (Value, &'static str) {
        let mut m = json!({"host": host, "name": name, "state": state, "labels": labels});
        for (k, x) in kw.as_object().unwrap() {
            m[k] = x.clone();
        }
        (m, v)
    }

    fn waiting(job: &str, labels: &str, v: &'static str) -> (Value, &'static str) {
        (
            json!({"pool": "unity", "repo": "game", "branch": "main", "stuck": "false", "job_name": job,
                "workflow": job, "labels": labels}),
            v,
        )
    }

    const FULL: &str = "self-hosted,linux,unity-full,lan";
    const WIDE: &str = "self-hosted,Linux,unity-full";

    fn board() -> Infra {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.instant.insert(
            "runners",
            series(vec![
                runner("razer", "razer-unity-pool-1", "running", "6000", FULL,
                    json!({"repo": "game", "branch": "main", "job_name": "Multi", "workflow": "Multi"})),
                runner("razer", "razer-unity-pool-2", "running", "1320", FULL,
                    json!({"repo": "game", "pr": "2210", "job_name": "Tests shard 2/3", "workflow": "Tests"})),
                runner("aws", "aws-unity-pool-1", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-2", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-3", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-4", "idle", "0", WIDE, json!({})),
                runner("spot", "spot-unity-pool-1", "offline", "0", WIDE, json!({})),
                runner("spot", "spot-unity-pool-2", "offline", "0", WIDE, json!({})),
            ]),
        );
        i.instant.insert(
            "job_kind",
            series(vec![
                (
                    json!({"runner": "razer-unity-pool-1", "kind": "unity"}),
                    "1",
                ),
                (
                    json!({"runner": "razer-unity-pool-2", "kind": "unity"}),
                    "1",
                ),
            ]),
        );
        i.instant.insert(
            "waiting",
            series(vec![
                waiting(
                    "HD tests",
                    "self-hosted,linux,unity-full,hd-library",
                    "4320",
                ),
                waiting("HD tests", "self-hosted,linux,unity-full,hd-library", "100"),
                waiting("Soak", FULL, "3480"),
                waiting("Wide", WIDE, "30"),
                (
                    json!({"pool": "other", "repo": "x", "stuck": "true"}),
                    "999999",
                ),
            ]),
        );
        i.instant.insert(
            "job_usual",
            series(vec![
                (
                    json!({"pool": "unity", "workflow": "Multi", "quantile": "0.5"}),
                    "9180",
                ),
                (
                    json!({"pool": "unity", "workflow": "Multi", "quantile": "0.9"}),
                    "10000",
                ),
                (
                    json!({"pool": "unity", "workflow": "Tests", "quantile": "0.5"}),
                    "2640",
                ),
                (
                    json!({"pool": "unity", "workflow": "Tests", "quantile": "0.9"}),
                    "3000",
                ),
            ]),
        );
        i
    }

    #[test]
    fn the_runners_table_lists_only_runners_running_a_job_longest_first() {
        let ci = build(&board());
        let at: Vec<_> = ci
            .rows
            .iter()
            .map(|r| (r.host.as_str(), r.slot.as_str(), r.state.as_str()))
            .collect();
        assert_eq!(at, [("razer", "1", "busy"), ("razer", "2", "busy"),]);
        let multi = &ci.rows[0];
        assert_eq!(
            (multi.job.as_str(), multi.ran, multi.usual),
            ("Multi", Some(6000), Some(9180))
        );
        assert!(multi.late, "past the hour is amber whatever its usual");
        assert!(!ci.rows[1].late, "22m is under its 3000s p90");
        assert_eq!((ci.hosts, ci.slots, ci.busy), (3, 6, 2));
    }

    /// An agnostic slot takes the unity, light and heavy caps, so its runner row names no
    /// kind: the job's kind is `ci_runner_job`'s.
    #[test]
    fn a_light_job_on_a_unity_slot_reads_light_and_is_judged_by_lights_usual() {
        let mut i = board();
        i.instant
            .get_mut("runners")
            .unwrap()
            .extend(series(vec![runner(
                "razer",
                "razer-unity-pool-3",
                "running",
                "900",
                "self-hosted,linux,unity,light,heavy",
                json!({"repo": "web", "pr": "77", "job_name": "Checks", "workflow": "Checks"}),
            )]));
        i.instant.get_mut("job_kind").unwrap().extend(series(vec![(
            json!({"runner": "razer-unity-pool-3", "kind": "light"}),
            "1",
        )]));
        i.instant.get_mut("job_usual").unwrap().extend(series(vec![
            (
                json!({"pool": "light", "workflow": "Checks", "quantile": "0.5"}),
                "600",
            ),
            (
                json!({"pool": "light", "workflow": "Checks", "quantile": "0.9"}),
                "800",
            ),
            (
                json!({"pool": "unity", "workflow": "Checks", "quantile": "0.5"}),
                "5000",
            ),
            (
                json!({"pool": "unity", "workflow": "Checks", "quantile": "0.9"}),
                "6000",
            ),
        ]));
        i.ci = build(&i);
        let ci = &i.ci;
        let checks = ci.rows.iter().find(|r| r.job == "Checks").unwrap();
        assert_eq!(
            (checks.pool.as_str(), checks.usual, checks.late),
            ("light", Some(600), true),
            "light's usual, and 900s is past light's 800s p90"
        );
        assert_eq!(
            checks.link("pool"),
            Some(Link::to(Kind::Pool, "light")),
            "the row opens the light pool's page"
        );
        assert_eq!(
            running_by_host(&i)["razer"],
            ["[unity] game x2", "[light] web"]
        );
        // A runner read with two kinds at once is neither, so hash order never picks one.
        i.instant.get_mut("job_kind").unwrap().extend(series(vec![(
            json!({"runner": "razer-unity-pool-3", "kind": "unity"}),
            "1",
        )]));
        let checks = build(&i)
            .rows
            .into_iter()
            .find(|r| r.job == "Checks")
            .unwrap();
        assert_eq!((checks.pool.as_str(), checks.usual), ("", None));
    }

    #[test]
    fn a_queued_job_names_the_hosts_that_can_take_it_free_ones_first() {
        let ci = build(&board());
        let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
        assert_eq!(soak.needs, ["unity-full", "lan"]);
        assert_eq!(
            soak.can,
            [Fit {
                host: "razer".into(),
                state: "busy".into()
            }]
        );
        assert!(!soak.stuck);
        // Matched without regard to case: aws holds `Linux`, the job asks `linux`.
        let wide = ci.queue.iter().find(|q| q.job == "Wide").unwrap();
        assert_eq!(
            wide.can[0],
            Fit {
                host: "aws".into(),
                state: "idle".into()
            }
        );
        // A busy host after the free one, and an offline one not at all.
        assert_eq!(
            wide.can[1..],
            [Fit {
                host: "razer".into(),
                state: "busy".into()
            }]
        );
        assert_eq!(
            (ci.queued, ci.oldest),
            (4, 4320),
            "the stuck run is no queue"
        );
    }

    #[test]
    fn a_job_no_online_runner_can_take_is_a_problem_naming_the_missing_label() {
        let ci = build(&board());
        let hd = &ci.problems()[0];
        assert_eq!((hd.job.as_str(), hd.n, hd.wait), ("HD tests", 2, 4320));
        assert_eq!(hd.missing, ["hd-library"]);
        assert_eq!(
            hd.problem(),
            "HD tests (game) needs [unity-full, hd-library]: no online runner holds hd-library"
        );
        assert_eq!(ci.problems().len(), 1, "Soak fits razer");
        // The red line carries the count of waiting jobs of that kind.
        assert_eq!(
            ci.red,
            ["HD tests (game) needs [unity-full, hd-library]: no online runner holds hd-library (2 jobs)"]
        );
        // A label held by a runner that is offline is still missing: it cannot take the job.
        let mut i = board();
        i.instant.insert(
            "runners",
            series(vec![runner(
                "razer",
                "razer-unity-pool-1",
                "offline",
                "0",
                FULL,
                json!({}),
            )]),
        );
        let ci = build(&i);
        let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
        assert_eq!(soak.missing, ["unity-full", "lan"]);
    }

    /// ar-5477: an ephemeral pool holds its labels with no pod running, and GitHub lists a busy
    /// scale-set runner with none, so its jobs are never stuck. A pool serves its own forge, and a
    /// repo-scoped one only its repo.
    #[test]
    fn a_pool_with_no_pod_holds_its_labels_for_its_forge_and_scope() {
        let mut i = board();
        let job = |job: &str, repo: &str, forge: &str, labels: &str| {
            (
                json!({"pool": "light", "repo": repo, "forge": forge, "stuck": "false",
                    "job_name": job, "workflow": job, "labels": labels}),
                "600",
            )
        };
        i.instant.insert(
            "waiting",
            series(vec![
                job("gate", ".dotfiles", "github", "self-hosted,linux,x64,light"),
                job("Type Check", "platform", "github", "light"),
                job("Integration", "platform", "github", "heavy"),
                job("kustomize-builds", "home-config", "forgejo", "docker"),
                job("compose", "platform", "github", "docker"),
                job("private", "game", "github", "self-hosted,arc-repo-dotfiles"),
            ]),
        );
        i.instant.insert(
            "pools",
            series(vec![
                (json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                    "labels": "self-hosted,linux,x64,light,arc-org-light"}), "15"),
                (json!({"name": "arc-repo-dotfiles", "forge": "github", "scope": "Kblack0610/.dotfiles",
                    "labels": "self-hosted,linux,x64,light,arc-repo-dotfiles"}), "20"),
                (json!({"name": "forgejo-runner", "forge": "forgejo", "scope": "org",
                    "labels": "docker,linux-amd64,self-hosted,linux,x64,light"}), "7"),
            ]),
        );
        let ci = build(&i);
        let can = |job: &str| {
            let q = ci.queue.iter().find(|q| q.job == job).unwrap();
            (
                q.stuck,
                q.can
                    .iter()
                    .map(|f| format!("{} {}", f.host, f.state))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            can("gate"),
            (
                false,
                vec!["arc-org-light pool".into(), "arc-repo-dotfiles pool".into()]
            )
        );
        assert_eq!(
            can("Type Check"),
            (false, vec!["arc-org-light pool".into()])
        );
        assert_eq!(
            can("kustomize-builds"),
            (false, vec!["forgejo-runner pool".into()])
        );
        // No pool holds heavy; a Forgejo pool takes no GitHub job; a repo pool no other repo's.
        assert_eq!(can("Integration"), (true, vec![]));
        assert_eq!(can("compose"), (true, vec![]));
        assert_eq!(can("private"), (true, vec![]));
        let red = ci.red.join("\n");
        assert!(!red.contains("holds light"), "{red}");
        assert!(
            red.contains("Integration (platform) needs [heavy]: no online runner holds heavy"),
            "{red}"
        );
        assert!(
            red.contains("compose (platform) needs [docker]: no online runner holds docker"),
            "{red}"
        );
        assert!(!red.contains("kustomize-builds"), "{red}");
        // Nor are a pool's jobs fleet-bench's "no runner matches" finding.
        let m = pool_match(&i, 0);
        assert_eq!(m.len(), 1);
        assert_eq!(
            m[0].labels,
            "light/arc-repo-dotfiles,self-hosted | docker | heavy"
        );
    }

    /// GitHub's own runners hold their label, not ours: a hosted job that waits is queued on
    /// GitHub, never stuck (2026-11-25: `hub ci` flagged every .dotfiles check). It keeps its
    /// kind; `hosted="true"` alone says where it runs.
    #[test]
    fn a_github_hosted_job_waits_but_is_never_stuck() {
        let mut i = board();
        let job = |name: &str, hosted: &str| {
            json!({"pool": "personal", "repo": ".dotfiles", "job_name": name, "hosted": hosted,
                "labels": "ubuntu-24.04", "stuck": "false"})
        };
        i.instant.insert(
            "waiting",
            series(vec![
                (job("gate", "true"), "300"),
                // Negative control: the same job off GitHub's runners is one nobody holds.
                (job("own", "false"), "300"),
                waiting("Soak", "self-hosted,no-such-label", "10"),
            ]),
        );
        let ci = build(&i);
        let hosted = ci.queue.iter().find(|q| q.job == "gate").unwrap();
        assert!(!hosted.stuck);
        assert!(hosted.hosted);
        assert_eq!(
            (hosted.pool.as_str(), hosted.at.as_str()),
            ("personal", HOSTED)
        );
        assert_eq!(ci.queued, 3);
        let mut stuck: Vec<&str> = ci.problems().iter().map(|q| q.job.as_str()).collect();
        stuck.sort();
        assert_eq!(
            stuck,
            ["Soak", "own"],
            "an unheld label on our own pool still reads stuck"
        );
        assert!(ci.red.iter().all(|l| !l.contains("gate")), "{:?}", ci.red);
    }

    #[test]
    fn each_label_held_but_never_together_says_so() {
        let mut i = board();
        i.instant.insert(
            "runners",
            series(vec![
                runner("a", "a-1", "idle", "0", "self-hosted,unity-full", json!({})),
                runner("b", "b-1", "idle", "0", "self-hosted,lan", json!({})),
            ]),
        );
        i.instant
            .insert("waiting", series(vec![waiting("Soak", FULL, "10")]));
        let q = &build(&i).queue[0];
        assert!(q.missing.is_empty() && q.stuck);
        assert!(q
            .problem()
            .contains("no one online runner holds all of them"));
    }

    /// NEXT: an idle fitting slot starts it now; else the busy one that frees first by its usual
    /// time less its run; no fitting slot with a usual time says nothing.
    #[test]
    fn a_queued_job_starts_on_the_fitting_slot_that_frees_first() {
        let ci = build(&board());
        let q = |job: &str| ci.queue.iter().find(|q| q.job == job).unwrap();
        // razer-1 runs Multi 6000s of a 9180s usual, razer-2 Tests 1320s of 2640s: 1320 left.
        assert_eq!(
            (q("Soak").at.as_str(), q("Soak").starts),
            ("razer", Some(1320))
        );
        assert_eq!((q("Wide").at.as_str(), q("Wide").starts), ("aws", Some(0)));
        assert_eq!(
            (q("HD tests").at.as_str(), q("HD tests").starts),
            ("", None)
        );
    }

    #[test]
    fn a_local_gate_is_a_busy_row_with_the_pr_of_its_branch() {
        let mut i = board();
        i.instant.insert(
            "gates",
            series(vec![(
                json!({"host": "workstation", "repo": "game", "branch": "main", "platform": "unity"}),
                "300",
            )]),
        );
        let ci = build(&i);
        let g = ci.rows.iter().find(|r| r.host == "workstation").unwrap();
        assert_eq!(
            (g.job.as_str(), g.slot.as_str(), g.ran),
            ("unity (local)", "-", Some(300))
        );
        assert_eq!(ci.hosts, 4);
    }

    #[test]
    fn a_local_gate_by_the_nodes_hostname_is_its_machines_row() {
        let mut i = board();
        i.instant.insert(
            "uname",
            series(vec![(
                json!({"host": "workstation", "nodename": "cachyos-x8664-main"}),
                "1",
            )]),
        );
        i.instant.insert(
            "gates",
            series(vec![(
                json!({"host": "cachyos-x8664-main", "repo": "game", "branch": "main", "platform": "unity"}),
                "300",
            )]),
        );
        let ci = build(&i);
        assert!(ci.rows.iter().any(|r| r.host == "workstation"));
        assert!(!ci.rows.iter().any(|r| r.host == "cachyos-x8664-main"));
        assert_eq!(ci.hosts, 4);
    }

    #[test]
    fn local_failures_fold_by_branch_and_platform_newest_first() {
        let mut i = board();
        let fail = |branch: &str, platform: &str, hour: &str, v: &'static str| {
            (
                json!({"repo": "game", "branch": branch, "platform": platform,
                    "result": "fail", "hour": hour}),
                v,
            )
        };
        i.instant.insert(
            "local_failed",
            series(vec![
                fail("feat/a", "linux", "7200", "2"),
                fail("feat/a", "linux", "3600", "1"),
                fail("feat/b", "android", "3600", "4"),
                fail("feat/c", "linux", "10800", "-1"),
            ]),
        );
        let ci = build(&i);
        let got: Vec<(&str, u32, i64)> = ci
            .local
            .iter()
            .map(|f| (f.branch.as_str(), f.n, f.last))
            .collect();
        // feat/c counted nothing, so it is no row.
        assert_eq!(got, [("feat/a", 3, 7200), ("feat/b", 4, 3600)]);
    }

    #[test]
    fn two_pods_reporting_one_runner_count_it_once_the_running_one_winning() {
        let mut i = board();
        i.instant.insert(
            "runners",
            series(vec![
                runner("razer", "razer-unity-pool-1", "idle", "0", FULL, json!({})),
                runner(
                    "razer",
                    "razer-unity-pool-1",
                    "running",
                    "5",
                    FULL,
                    json!({"pod": "b"}),
                ),
            ]),
        );
        let ci = build(&i);
        assert_eq!((ci.slots, ci.busy), (1, 1));
    }

    #[test]
    fn slots_are_numbered_by_the_runners_trailing_digits() {
        assert_eq!(slot_of("razer-laptop-unity-pool-2", "razer-laptop"), "2");
        assert_eq!(slot_of("forgejo-runner/3", "forgejo"), "3");
        assert_eq!(slot_of("mac-mini-builder", "mac-mini"), "builder");
    }

    /// fleet-bench's `prom_match_rows` bats case, moved here with the join.
    #[test]
    fn pool_match_counts_the_runners_that_fit_the_long_waiting_jobs_offline_out() {
        let l = "self-hosted,linux,unity-full";
        let mut i = Infra::default();
        i.instant.insert(
            "waiting",
            series(vec![
                (json!({"pool": "unity", "stuck": "false", "labels": "self-hosted,Linux,unity-full"}), "7200"),
                (json!({"pool": "unity", "stuck": "false", "labels": l}), "7000"),
                (json!({"pool": "unity", "stuck": "false", "labels": "self-hosted,macOS"}), "60"),
            ]),
        );
        let r = |name: &str, state: &str, labels: &str, kw: Value| {
            runner("h", name, state, "5", labels, kw)
        };
        i.instant.insert(
            "runners",
            series(vec![
                r("razer-1", "running", l, json!({})),
                r("razer-1", "running", l, json!({"pod": "b"})),
                r("razer-2", "idle", l, json!({})),
                r("razer-3", "idle", l, json!({})),
                r("razer-4", "offline", l, json!({})),
                r("mac-1", "idle", "macOS,unity-full", json!({})),
                r("cachy-1", "idle", "self-hosted,linux", json!({})),
            ]),
        );
        let m = pool_match(&i, 3600);
        assert_eq!(
            m,
            [PoolMatch {
                pool: "unity".into(),
                slots: 3,
                busy: 1,
                runners: 4,
                labels: "unity/linux,self-hosted,unity-full".into()
            }]
        );
        assert!(pool_match_rows(&i, 3600)
            .contains("cc:pool_match_labels\tunity/linux,self-hosted,unity-full\t1\n"));
        assert!(pool_match(&i, 9000).is_empty(), "nothing waits that long");
        i.instant.remove("runners");
        assert!(
            pool_match(&i, 3600).is_empty(),
            "no runner read, so no match"
        );
    }

    /// NEXT is the oldest waiting group a machine fits (`Queued::can`), the same join that says
    /// where a job starts: a stuck job fits nowhere and is no machine's next.
    #[test]
    fn each_machine_s_next_is_the_oldest_waiting_job_it_fits() {
        let mut i = board();
        i.ci = build(&i);
        let next = next_by_host(&i);
        let first = |h: &str| {
            i.ci.queue
                .iter()
                .find(|q| q.can.iter().any(|f| f.host == h))
        };
        let razer = first("razer").expect("a queued job fits razer");
        assert_eq!(
            next["razer"].line(|s| format!("{}m", s / 60)),
            format!("{} ({}) {}m", razer.job, razer.repo, razer.wait / 60)
        );
        assert!(
            next.keys().all(|h| first(h).is_some()),
            "a machine with a next fits that job"
        );
        let stuck = i.ci.queue.iter().filter(|q| q.can.is_empty()).count();
        assert!(stuck > 0, "the board has a job no runner can take");
    }

    #[test]
    fn slots_and_queued_jobs_link_their_machine_and_pool() {
        let ci = build(&board());
        let (rows, s) = crate::table::View::new::<Slot>("", "busy", "", "").summary(&ci.rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(s.links[0]["host"], "#infra/machines/razer");
        assert_eq!(s.links[0]["pool"], "#infra/pools/unity");
        let (_, s) = crate::table::View::new::<Queued>("", "", "", "").summary(&ci.queue);
        assert!(s.links.iter().all(|l| l["pool"] == "#infra/pools/unity"));
        let can: Vec<String> = s
            .facets
            .iter()
            .find(|f| f.key == "can")
            .unwrap()
            .values
            .iter()
            .map(|v| v.value.clone())
            .collect();
        assert!(
            can.iter()
                .all(|h| ["razer", "aws", "spot"].contains(&h.as_str())),
            "{can:?}"
        );
    }

    /// The fleet plus the cluster (`jobpods::tests::cluster`): two light pods running and a
    /// forgejo job starting on ms-a2, tuf-b550 an idle CI node, one light pod with no room, and the exporter's row for
    /// one of the ms-a2 pods under its scale set's owner, `arc-org`.
    /// A machine's work as `set job xN`, one per line joined by `, `.
    fn works(h: &Host) -> String {
        h.work
            .iter()
            .map(|w| format!("{} {} x{}", w.set, w.job, w.n))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn clustered() -> Infra {
        let mut i = crate::machines::tests::fleet();
        for (k, s) in crate::jobpods::tests::cluster() {
            i.instant.insert(k, s);
        }
        i.instant
            .entry("runners")
            .or_default()
            .extend(series(vec![runner(
                "arc-org",
                "arc-org-light-runner-z5wfp",
                "running",
                "40",
                "self-hosted,linux,light",
                json!({"repo": "home-config", "job_name": "lint"}),
            )]));
        i
    }

    /// ar-5304: a CI node's row is what its job pods book of its allocatable, every CI node has
    /// one, an ARC runner is its pod on its node (no `arc-org` row, no slot, counted once), the
    /// old Unity slot's job stays a job in its machine's row, and the pods with no room wait.
    #[test]
    fn each_ci_node_reads_what_its_job_pods_book_and_the_slots_jobs_share_the_rows() {
        let mut i = clustered();
        // Each CI node's cores and busy share: 32 x 0.25 + 32 x 0.05 = 9.6 busy cores.
        let cc = |n: &str, h: &str, v: &'static str| (json!({"__name__": n, "host": h}), v);
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            cc("cc:host_cores", "ms-a2", "32"),
            cc("cc:host_cpu_busy_ratio", "ms-a2", "0.25"),
            cc("cc:host_cores", "tuf-b550", "32"),
            cc("cc:host_cpu_busy_ratio", "tuf-b550", "0.05"),
        ]));
        i.derive();
        let g = &i.ci.glance;
        let rows: Vec<(&str, u32, String, String)> = g
            .machines
            .iter()
            .map(|h| {
                let b = h.booked.map_or("-".into(), |b| b.cell());
                (h.host.as_str(), h.busy, b, works(h))
            })
            .collect();
        assert_eq!(
            rows,
            [
                // z5wfp's runner runs lint; q8zhv's pod runs with no job reported yet, and the
                // forgejo pod is placed and books its share but runs nothing.
                (
                    "ms-a2",
                    1,
                    "4.4/32 2.5G/92G".into(),
                    "arc-org-light starting x1, arc-org-light lint x1".into()
                ),
                ("tuf-b550", 0, "0.0/32 0B/63G".into(), String::new()),
                ("workstation", 1, "-".into(), "unity  x1".into()),
                ("mac-mini", 0, "-".into(), String::new()),
            ]
        );
        assert!(i.machines.iter().all(|m| m.host != "arc-org"));
        let arc = i.ci.rows.iter().find(|r| r.job == "lint").unwrap();
        assert_eq!((arc.host.as_str(), arc.pod), ("ms-a2", true));
        assert_eq!(g.busy, 2);
        let u = g.units.as_ref().unwrap();
        assert_eq!((format!("{:.2}", u.taken), u.total), ("4.38".into(), 64.0));
        // Real use sums each CI node's busy cores beside what its pods take.
        assert_eq!(
            u.line,
            "taken 4.4 of 64 (7%), free 59.6, real use 9.6 (15%)"
        );
        assert_eq!(
            g.pending_line().as_deref(),
            Some("waiting for room: arc-org-light (1.69 cpu 1.2G)")
        );
        assert_eq!(
            g.head(|s| format!("{}m", s / 60)),
            "2 running, 2 queued (oldest 15m), drain - (1h rate unread for unity), CPU used 10/64 cores (15%), taken 4.4/64 units (7%), 4/4 runners up, 4 done 24h, 50% passed"
        );
    }

    /// ar-6008: the `ci-build-slot` pause pod requests the Unity build slot's CPU. Its units are a
    /// TAKEN BY row of their own (ar-6359), never a running job, and a node that is down or
    /// quarantined says so.
    #[test]
    fn a_reservation_pod_is_reserved_cpu_on_its_row_and_a_down_node_says_so() {
        let mut i = clustered();
        let (pods, req) = crate::jobpods::tests::reservations();
        i.instant.get_mut("job_pods").unwrap().extend(pods);
        i.instant.get_mut("job_requests").unwrap().extend(req);
        i.instant.insert(
            "node_state",
            vec![
                crate::jobpods::tests::node_state("tuf-b550", "NotReady"),
                crate::jobpods::tests::node_state("tuf-b550", "cordoned"),
            ],
        );
        i.derive();
        let g = &i.ci.glance;
        let row = |h: &str| g.machines.iter().find(|m| m.host == h).unwrap();
        let (ms, tuf) = (row("ms-a2"), row("tuf-b550"));
        assert_eq!(
            works(ms),
            "arc-org-light starting x1, arc-org-light lint x1"
        );
        assert_eq!(ms.busy, 1, "a starting pod is booked, no job running");
        assert_eq!(ms.booked.unwrap().cell(), "11.7/32 23G/92G");
        assert_eq!((tuf.busy, tuf.work.len()), (0, 0));
        assert_eq!(tuf.booked.unwrap().cell(), "7.4/32 21G/63G");
        assert_eq!(tuf.state, "NotReady, cordoned");
        assert!(!ms.state.contains("NotReady"), "{}", ms.state);
        assert_eq!(
            g.busy, 2,
            "the reservations and the starting pod are no running job"
        );
        assert!(
            g.head(|s| format!("{}m", s / 60))
                .contains("taken 19.1/64 units (30%)"),
            "{}",
            g.head(|s| format!("{}m", s / 60))
        );
        let u = g.units.as_ref().unwrap();
        assert_eq!(u.rows[0][..4], ["ci-build-slot", "2", "7.36", "14.7"]);
        assert_eq!(
            g.pending_line().as_deref(),
            Some("waiting for room: arc-org-light (1.69 cpu 1.2G)")
        );
    }

    /// The CI alert is runner liveness alone: an offline Forgejo registration (an ephemeral pod between jobs) and a
    /// tripped domain watch leave it ok, one GitHub runner down turns it red, and up plus down
    /// is the roster every time.
    #[test]
    fn the_ci_alert_is_red_only_while_a_runner_is_down() {
        let mut i = crate::machines::tests::fleet();
        let mut rows = i.get("runners").to_vec();
        // The fleet's offline burst-1 aside, every GitHub runner is up.
        rows.retain(|s| s.label("name") != "burst-1");
        rows.extend(series(vec![(
            json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-forgejo", "state": "offline",
            "site": "local", "forge": "forgejo"}),
            "1",
        )]));
        i.instant.insert("runners", rows);
        i.instant.entry("cc").or_default().extend(series(vec![(
            json!({"__name__": "cc:domain_status", "domain": "ci"}),
            "1",
        )]));
        i.derive();
        let g = &i.ci.glance;
        assert_eq!((g.level, g.alert), (Level::Warn, Level::Ok));
        assert_eq!((g.up, g.expected), (3, 3));
        // A rollout's stale second report of an idle runner is not a runner down, and a runner
        // reported up twice counts once.
        let mut rows = i.get("runners").to_vec();
        rows.extend(series(vec![
            (
                json!({"__name__": "github_runner_state",
                "host": "cachyos-x8664-main", "name": "ws-unity-2", "state": "missing",
                "site": "home"}),
                "1",
            ),
            (
                json!({"__name__": "github_runner_state",
                "host": "cachyos-x8664-main", "name": "ws-unity-2", "state": "idle",
                "site": "home"}),
                "1",
            ),
        ]));
        i.instant.insert("runners", rows);
        i.derive();
        let g = &i.ci.glance;
        assert_eq!((g.up, g.expected, g.alert), (3, 3, Level::Ok));
        let mut rows = i.get("runners").to_vec();
        rows.extend(series(vec![(
            json!({"__name__": "github_runner_state",
            "host": "cachyos-x8664-main", "name": "ws-gate-9", "state": "offline",
            "site": "local"}),
            "1",
        )]));
        i.instant.insert("runners", rows);
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(g.alert, Level::Red);
        assert_eq!((g.up, g.expected), (3, 4));
        assert!(g.head(|s| format!("{s}s")).contains("3/4 runners up"));
        // No runner read at all: no verdict, never ok.
        i.instant.insert("runners", vec![]);
        i.derive();
        assert_eq!(i.ci.glance.alert, Level::Nodata);
    }

    /// ar-6260: the 1h and 5h finished counts sum over the kinds that report them and sit
    /// beside the 24h figure; a window no kind reports (the local gates never do) prints nothing.
    #[test]
    fn the_head_shows_the_short_windows_beside_the_day_only_once_a_kind_reports_them() {
        let mut i = crate::machines::tests::fleet();
        i.derive();
        let dur = |s: i64| format!("{}m", s / 60);
        assert_eq!((i.ci.glance.done_1h, i.ci.glance.done_5h), (None, None));
        assert!(!i.ci.glance.head(dur).contains("done 1h"));
        let mut rows = i.get("cc").to_vec();
        let cc = |n: &str, p: &str, v: &str| json!({"__name__": n, "pool": p, "v": v});
        rows.extend(crate::machines::tests::series(vec![
            cc("cc:pool_done_24h", "unity", "20"),
            cc("cc:pool_done_1h", "unity", "2"),
            cc("cc:pool_done_5h", "unity", "9"),
            cc("cc:pool_done_1h", "macos", "0"),
            cc("cc:pool_done_5h", "macos", "1"),
        ]));
        i.instant.insert("cc", rows);
        i.derive();
        let g = &i.ci.glance;
        assert_eq!((g.done_1h, g.done_5h, g.done), (Some(2), Some(10), 24));
        assert_eq!(
            g.head(dur),
            "1 running, 2 queued (oldest 15m), drains in ~60m at 2 jobs/h (unity last), 3/3 runners up, 2 done 1h, 10 done 5h, 24 done 24h, 50% passed"
        );
        let unity = g.kinds.iter().find(|k| k.kind == "unity").unwrap();
        assert_eq!((unity.done_1h, unity.done_5h), (Some(2.0), Some(9.0)));
    }

    /// The head line is served worded, so agent-web draws the TUI's own line (ar-3372).
    #[test]
    fn the_glance_serves_its_head_and_waiting_lines_as_strings() {
        let mut i = crate::machines::tests::fleet();
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(g.head, g.head(|s| crate::display::fmt::dur_secs(s as f64)));
        assert!(
            g.head.starts_with("1 running, 2 queued (oldest 15m)"),
            "{}",
            g.head
        );
        assert_eq!(g.pending_line, g.pending_line());
        let json = serde_json::to_value(g).unwrap();
        assert_eq!(json["head"], g.head.as_str());
    }

    /// ar-3326: the glance every surface renders counts each slot once and names what the slots
    /// are doing.
    #[test]
    fn the_glance_counts_each_slot_once() {
        let mut i = crate::machines::tests::fleet();
        i.derive();
        let g = &i.ci.glance;
        // Running and queued only: an idle slot is no count.
        assert_eq!((g.busy, g.queued, g.done), (1, 2, 4));
        // No CI node read: nothing booked, and the head says nothing of it.
        assert_eq!(
            g.head(|s| format!("{}m", s / 60)),
            "1 running, 2 queued (oldest 15m), drain - (1h rate unread for unity), 3/3 runners up, 4 done 24h, 50% passed"
        );
        assert!(g.units.is_none() && g.machines.iter().all(|h| h.booked.is_none()));
        let hosts: Vec<(&str, String)> = g
            .machines
            .iter()
            .map(|h| (h.host.as_str(), works(h)))
            .collect();
        assert_eq!(
            hosts,
            [
                ("workstation", "unity  x1".to_string()),
                ("mac-mini", String::new())
            ]
        );
        assert!(g.down.is_empty(), "{:?}", g.down);
        assert_eq!((g.up, g.expected, g.alert), (3, 3, Level::Ok));
        let kinds: Vec<&str> = g.kinds.iter().map(|k| k.kind.as_str()).collect();
        assert_eq!(kinds, ["unity", "gates", "macos"]);
        // The waybar chip (.config/waybar/ci_runners.sh) reads these JSON keys by name, and its
        // bats suite feeds a fixture, so a renamed field shows here first.
        let v = serde_json::to_value(g).unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(
            keys(&v),
            [
                "alert",
                "busy",
                "cpu",
                "done",
                "done_1h",
                "done_5h",
                "down",
                "drain",
                "expected",
                "feed",
                "head",
                "hosted",
                "idle",
                "kinds",
                "level",
                "long",
                "machines",
                "next",
                "oldest",
                "parts",
                "pass",
                "pass_1h",
                "pass_5h",
                "pending",
                "pending_line",
                "queued",
                "runs",
                "units",
                "unity",
                "up",
                "waiting",
                "waiting_more"
            ]
        );
        assert_eq!(
            keys(&v["kinds"][0]),
            [
                "done", "done_1h", "done_5h", "kind", "oldest", "pass", "running", "usual",
                "waiting"
            ]
        );
        assert_eq!(
            keys(&v["machines"][0]),
            ["booked", "busy", "cpu", "host", "load", "next", "state", "work"]
        );
        // No status series: the lowercase word the chip maps to "no data".
        assert_eq!(v["level"], "nodata");
        // Load per core, for the chip's hot row; a host missing a reading has none.
        for m in i.machines.iter_mut() {
            if m.host == "workstation" {
                (m.load, m.cores) = (Some(36.0), Some(24.0));
            }
        }
        let g = glance(&i);
        let load = |h: &str| g.machines.iter().find(|m| m.host == h).unwrap().load;
        assert_eq!((load("workstation"), load("mac-mini")), (Some(1.5), None));
    }

    #[test]
    fn the_day_counts_runs_since_midnight_by_outcome_and_a_cancel_or_skip_is_no_pass_or_fail() {
        let mut i = Infra::default();
        let h = |hour: i64, conc: &str, scope: &str| json!({"hour": hour.to_string(), "conclusion": conc, "scope": scope});
        i.instant.insert(
            "hourly",
            series(vec![
                (h(1000, "success", "main"), "6"),
                (h(1000, "failure", "main"), "1"),
                (h(1000, "timed_out", "branch"), "2"),
                (h(1000, "cancelled", "branch"), "3"),
                (h(1000, "skipped", "branch"), "9"),
                (h(900, "success", "main"), "50"),
            ]),
        );
        i.instant.insert(
            "local_hourly",
            series(vec![
                (json!({"hour": "1000", "result": "pass"}), "1"),
                (json!({"hour": "1000", "result": "fail"}), "1"),
            ]),
        );
        let d = day(&i, 1000);
        assert_eq!(
            (d.runs, d.failed_main, d.failed_branch, d.cancelled),
            (12, 1, 2, 3)
        );
        assert_eq!(
            d.pass,
            Some(6.0 / 9.0),
            "passed of passed and failed; a cancel is neither"
        );
        assert_eq!((d.local, d.local_pass, d.read), (2, Some(0.5), true));
        assert_eq!(
            day(&Infra::default(), 1000),
            Day::default(),
            "nothing read is not a zero day"
        );
    }

    /// ar-6344: the shards of one workflow are one queue row, over the runs they belong to.
    #[test]
    fn the_shards_of_one_workflow_are_one_queue_row_with_their_runs() {
        let mut i = board();
        let shard = |job: &str, run: u32, id: u32, wait: &'static str| {
            (
                json!({"pool": "unity", "repo": "game", "branch": "main", "stuck": "false",
                    "job_name": job, "workflow": "Tests", "labels": FULL,
                    "url": format!("https://github.com/o/game/actions/runs/{run}/job/{id}")}),
                wait,
            )
        };
        i.instant.insert(
            "waiting",
            series(vec![
                shard("Tests shard 1/3", 1, 11, "60"),
                shard("Tests shard 2/3", 1, 12, "90"),
                shard("Tests shard 1/3", 2, 21, "30"),
                waiting("Soak", FULL, "10"),
            ]),
        );
        let ci = build(&i);
        assert_eq!(ci.queue.len(), 2);
        let q = ci.queue.iter().find(|q| q.job == "Tests").unwrap();
        assert_eq!((q.n, q.runs, q.wait), (3, 2, 90));
        assert_eq!(q.branch, "main", "the branch every shard shares");
        assert_eq!(q.reference(), "main");
        let soak = ci.queue.iter().find(|q| q.job == "Soak").unwrap();
        assert_eq!((soak.n, soak.runs), (1, 1));
    }

    /// ar-6344: an org-scoped pool takes no job of an owner that has repo-scoped pools of its own.
    #[test]
    fn an_org_pool_is_not_named_for_a_personal_owners_job() {
        let mut i = board();
        let job = |repo: &str, owner: &str| {
            (
                json!({"pool": "light", "repo": repo, "forge": "github", "stuck": "false",
                    "job_name": repo, "workflow": repo, "labels": "self-hosted,linux,x64,light",
                    "url": format!("https://github.com/{owner}/{repo}/actions/runs/1/job/2")}),
                "60",
            )
        };
        i.instant.insert(
            "waiting",
            series(vec![
                job(".dotfiles", "Kblack0610"),
                job("platform", "some-org"),
            ]),
        );
        i.instant.insert(
            "pools",
            series(vec![
                (json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                    "labels": "self-hosted,linux,x64,light,arc-org-light"}), "15"),
                (json!({"name": "arc-repo-dotfiles", "forge": "github", "scope": "Kblack0610/.dotfiles",
                    "labels": "self-hosted,linux,x64,light,arc-repo-dotfiles"}), "20"),
            ]),
        );
        let ci = build(&i);
        let can = |repo: &str| -> Vec<String> {
            let q = ci.queue.iter().find(|q| q.repo == repo).unwrap();
            q.can.iter().map(|f| f.host.clone()).collect()
        };
        assert_eq!(can(".dotfiles"), ["arc-repo-dotfiles"]);
        assert_eq!(can("platform"), ["arc-org-light"]);
    }

    /// A failed pod read (2026-11-28: every CI node read 0.2/20 while 44 jobs ran on `unknown`,
    /// `arc` and `arc-org`) is the feed line; the exporter's ARC hosts fold into one row that
    /// says so, and no taken figure is drawn from other namespaces alone.
    #[test]
    fn a_failed_pod_read_says_so_and_names_no_arc_host_a_machine() {
        let mut i = clustered();
        i.instant.remove("job_pods");
        i.unread.push((
            "job_pods",
            "prom did not answer (curl exit status: 28)".into(),
        ));
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(
            g.feed.as_deref(),
            Some("cluster pods unread (job_pods: prom did not answer (curl exit status: 28)): ARC jobs on one cluster row, taken hidden; \
             runner exporter missed its last scrape: runner rows may be missing")
        );
        let hosts: Vec<&str> = g.machines.iter().map(|h| h.host.as_str()).collect();
        assert!(
            !hosts.iter().any(|h| crate::infra::ephemeral_host(h)),
            "{hosts:?}"
        );
        let cluster = g
            .machines
            .iter()
            .find(|h| h.host == "cluster (pods unread)")
            .unwrap();
        assert_eq!(cluster.busy, 1);
        assert!(g.machines.iter().all(|h| h.booked.is_none()));
        assert!(g.units.is_none());
        // A read that answers puts the runner back on its pod's node.
        let mut ok = clustered();
        ok.derive();
        assert_eq!(ok.ci.glance.feed, i.feed().map(String::from));
        assert!(ok.ci.glance.units.is_some());
    }

    /// ar-6344: a scale-set runner GitHub still lists after its pod is gone has no row and no slot,
    /// so no machine named `unknown` appears.
    #[test]
    fn a_listed_runner_whose_pod_is_gone_has_no_row_and_no_host() {
        let mut i = clustered();
        i.instant.entry("pools").or_default().extend(series(vec![(
            json!({"name": "arc-org-light", "forge": "github", "scope": "org",
                "labels": "self-hosted,linux,light,arc-org-light"}),
            "15",
        )]));
        i.instant.entry("runners").or_default().extend(series(vec![
            runner(
                "unknown",
                "arc-org-light-runner-gone1",
                "running",
                "40",
                "self-hosted,linux,light",
                json!({"repo": "home-config", "job_name": "lint"}),
            ),
            runner(
                "unknown",
                "arc-org-light-runner-gone2",
                "idle",
                "0",
                "self-hosted,linux,light",
                json!({}),
            ),
        ]));
        i.derive();
        let hosts: Vec<&str> =
            i.ci.glance
                .machines
                .iter()
                .map(|h| h.host.as_str())
                .collect();
        assert!(!hosts.contains(&"unknown"), "{hosts:?}");
        assert!(
            i.ci.rows.iter().all(|r| r.host != "unknown"),
            "{:?}",
            i.ci.rows
        );
        assert!(i
            .ci
            .rows
            .iter()
            .all(|r| r.job != "lint" || r.host == "ms-a2"));
    }
    fn pool(name: &str, labels: &str, max: &'static str) -> (Value, &'static str) {
        (
            json!({"name": name, "forge": "github", "scope": "org", "labels": labels}),
            max,
        )
    }

    /// Forgejo `one-job --wait` pods running on ms-a2, `n` of them, added to the fleet.
    fn forgejo_pods(i: &mut Infra, n: usize) {
        let (mut pods, mut req) = (vec![], vec![]);
        for k in 0..n {
            let name = format!("forgejo-runner-aaaaa-{k}");
            let (p, r) = crate::jobpods::tests::pod(
                &name,
                "Job",
                "forgejo-runner-aaaaa",
                "ms-a2",
                "Running",
                "1",
                "100000000",
            );
            pods.push(p);
            req.extend(r);
        }
        i.instant.insert("job_pods", pods);
        i.instant.insert("job_requests", req);
        i.instant.insert(
            "ci_alloc",
            crate::jobpods::tests::alloc("ms-a2", "32", "98768805888")
                .into_iter()
                .collect(),
        );
    }

    fn forgejo_busy(i: &mut Infra, n: &'static str) {
        i.instant.insert(
            "pool_running",
            series(vec![(
                json!({"__name__": "github_pool_jobs_running", "pool": "forgejo"}),
                n,
            )]),
        );
    }

    fn running_of(g: &Glance, kind: &str) -> u32 {
        g.kinds
            .iter()
            .find(|k| k.kind == kind)
            .map_or(0, |k| k.running.unwrap_or(0.0) as u32)
    }

    /// The head's running count is the KIND table's running summed, with the jobs no kind names on
    /// an `other` row, and a Forgejo pod with no job is idle, never starting.
    #[test]
    fn the_head_running_is_the_kind_tables_sum_and_an_idle_forgejo_pod_is_no_start() {
        let mut i = crate::machines::tests::fleet();
        forgejo_pods(&mut i, 5);
        forgejo_busy(&mut i, "2");
        // A busy runner whose job kind the exporter has not named.
        i.instant.get_mut("runners").unwrap().extend(series(vec![(
            json!({"__name__": "github_runner_state", "host": "mac-mini", "name": "mini-2",
                "state": "running", "site": "home"}),
            "1",
        )]));
        i.derive();
        let g = &i.ci.glance;
        let sum: u32 = g
            .kinds
            .iter()
            .map(|k| k.running.unwrap_or(0.0) as u32)
            .sum();
        assert_eq!(g.busy, sum, "{:?}", g.kinds);
        assert_eq!(running_of(g, "unity"), 1);
        assert_eq!(running_of(g, "forgejo"), 2);
        assert_eq!(running_of(g, "other"), 1);
        assert_eq!(g.busy, 4);
        // 5 pods, 2 jobs: three idle, and none of them starting.
        assert_eq!(g.idle, Some(3));
        assert!(starting(&i).is_empty(), "{:?}", starting(&i));
        // Negative control: with Forgejo's busy series unread no pod is called idle, and no kind
        // row claims jobs it was not told of.
        i.instant.remove("pool_running");
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(g.idle, None);
        assert_eq!(running_of(g, "forgejo"), 0);
        assert_eq!(g.busy, running_of(g, "unity") + running_of(g, "other"));
        assert_eq!(g.busy, 2);
    }

    /// GitHub's own runners' jobs running count in their own kind's RUNNING, seated on machine
    /// `HOSTED`, and so in the head, which still equals the KIND column summed. No kind row is
    /// named github-hosted: it is a place, not a kind.
    #[test]
    fn hosted_jobs_running_count_in_their_kind_on_the_github_hosted_seat() {
        let mut i = crate::machines::tests::fleet();
        i.instant.insert(
            "hosted",
            series(vec![
                (json!({"repo": ".dotfiles", "pool": "personal"}), "32"),
                (json!({"repo": "web", "pool": "other"}), "8"),
                (json!({"repo": "quiet", "pool": "personal"}), "0"),
            ]),
        );
        i.derive();
        let g = &i.ci.glance;
        assert!(g.kinds.iter().all(|k| k.kind != HOSTED), "{:?}", g.kinds);
        assert_eq!(running_of(g, "personal"), 32);
        let kinds: u32 = g.kinds.iter().filter_map(|k| k.running).sum::<f64>() as u32;
        assert_eq!(g.busy, kinds);
        assert_eq!(g.busy, 41);
        assert!(g.head.starts_with("41 running"), "{}", g.head);
        let personal = i.pools.iter().find(|p| p.pool == "personal").unwrap();
        let seats: Vec<(&str, u32)> = personal
            .machines
            .iter()
            .map(|m| (m.host.as_str(), m.running))
            .collect();
        assert_eq!(seats, [(HOSTED, 32)]);
        // Negative control: no hosted job running, no kind gains one and no seat is GitHub's.
        let mut n = crate::machines::tests::fleet();
        n.derive();
        assert_eq!(running_of(&n.ci.glance, "personal"), 0);
        assert_eq!(n.ci.glance.busy, 1);
        assert!(n
            .pools
            .iter()
            .flat_map(|p| &p.machines)
            .all(|m| m.host != HOSTED));
    }

    /// The drain ETA is the queue over the last hour's finished jobs, `-` with the reason when
    /// the pace is unread or zero.
    #[test]
    fn the_drain_is_the_queue_over_the_hours_pace_and_says_why_when_it_has_none() {
        let cc = |n: &str, v: &'static str| (json!({"__name__": n, "pool": "unity"}), v);
        let mut i = crate::machines::tests::fleet();
        i.instant
            .get_mut("cc")
            .unwrap()
            .extend(series(vec![cc("cc:pool_done_1h", "4")]));
        i.derive();
        let d = i.ci.glance.drain.clone().unwrap();
        // 2 waiting at 4 an hour: half an hour.
        assert_eq!((d.secs, d.per_hour, d.why), (Some(1800), 4, None));
        assert!(
            i.ci.glance
                .head
                .contains("drains in ~30m at 4 jobs/h (unity last)"),
            "{}",
            i.ci.glance.head
        );
        // Negative controls: a zero hour, and an unread one, are no ETA.
        let mut z = crate::machines::tests::fleet();
        z.instant
            .get_mut("cc")
            .unwrap()
            .extend(series(vec![cc("cc:pool_done_1h", "0")]));
        z.derive();
        let d = z.ci.glance.drain.clone().unwrap();
        assert_eq!(d.secs, None);
        assert_eq!(d.why.as_deref(), Some("no unity job done in 1h"));
        let mut u = crate::machines::tests::fleet();
        u.derive();
        let d = u.ci.glance.drain.clone().unwrap();
        assert_eq!(d.why.as_deref(), Some("1h rate unread for unity"));
        // Nothing waiting: nothing to drain.
        let mut n = crate::machines::tests::fleet();
        n.instant
            .get_mut("cc")
            .unwrap()
            .retain(|s| !(s.label("__name__") == "cc:pool_waiting" && s.label("pool") == "unity"));
        n.derive();
        assert_eq!(n.ci.glance.drain, None);
    }

    /// With pods running and no job kind read the pools count nothing, so the head takes the
    /// machine rows' count rather than read 0 over rows that show jobs.
    #[test]
    fn the_head_never_reads_zero_over_machine_rows_that_show_jobs() {
        let mut i = crate::machines::tests::fleet();
        forgejo_pods(&mut i, 2);
        i.instant.remove("job_kind");
        i.derive();
        let g = &i.ci.glance;
        let rows: u32 = g.machines.iter().map(|h| h.busy).sum();
        assert_eq!((g.busy, rows), (1, 1));
        // Negative control: with the kinds read the pools' own count is the head.
        let mut k = crate::machines::tests::fleet();
        forgejo_pods(&mut k, 2);
        k.derive();
        assert_eq!(k.ci.glance.busy, 1);
        assert!(k.ci.glance.kinds.iter().any(|p| p.running.is_some()));
    }

    /// The pool that drains last sets the ETA and its own pace is the rate beside it.
    #[test]
    fn the_drain_rate_is_the_pace_of_the_pool_that_sets_the_eta() {
        let cc = |n: &str, p: &str, v: &'static str| (json!({"__name__": n, "pool": p}), v);
        let mut i = crate::machines::tests::fleet();
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            cc("cc:pool_done_1h", "unity", "1"),
            cc("cc:pool_waiting", "macos", "10"),
            cc("cc:pool_done_1h", "macos", "100"),
        ]));
        i.derive();
        let d = i.ci.glance.drain.clone().unwrap();
        // unity: 2 waiting at 1 an hour is 2h; macos: 10 at 100 an hour is 6m.
        assert_eq!(
            (d.secs, d.per_hour, d.pool.as_str()),
            (Some(7200), 1, "unity")
        );
    }

    /// Runs come from the exporter's own count over every repo, and the head words runs and jobs.
    #[test]
    fn the_head_counts_runs_and_jobs_from_the_exporters_run_totals() {
        let runs = |status: &str, v: &'static str| {
            (
                json!({"__name__": "github_actions_runs", "repo": "dotfiles", "status": status}),
                v,
            )
        };
        let mut i = crate::machines::tests::fleet();
        i.instant.insert(
            "runs",
            series(vec![runs("queued", "32"), runs("in_progress", "9")]),
        );
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(
            g.runs,
            Some(Runs {
                running: 9,
                waiting: 32
            })
        );
        assert!(
            g.head
                .starts_with("1 jobs running, 32 runs (2 jobs) waiting"),
            "{}",
            g.head
        );
        // Negative control: no run totals, the old wording and no invented runs.
        let mut o = crate::machines::tests::fleet();
        o.derive();
        assert_eq!(o.ci.glance.runs, None);
        assert!(o.ci.glance.head.starts_with("1 running, 2 queued"));
    }

    /// Each waiting run is one row with its jobs waiting and how long its oldest has waited,
    /// oldest first, past `WAIT_RUNS` only a count.
    #[test]
    fn each_waiting_run_is_one_row_oldest_first_and_the_rest_a_count() {
        let job = |pr: &str, n: usize, v: String| {
            (
                json!({"__name__": "github_actions_job_waiting", "pool": "unity", "repo": "dotfiles",
                    "workflow": "ci", "job_name": format!("j{n}"), "branch": "b", "pr": pr,
                    "title": format!("title {pr}"), "stuck": "false",
                    "url": format!("https://github.com/o/r/actions/runs/{pr}/job/{n}"),
                    "labels": "self-hosted,linux,unity-full"}),
                v,
            )
        };
        let mut rows = vec![];
        for r in 0..(WAIT_RUNS + 3) {
            for n in 0..2 {
                // Run r has waited 100 + r seconds, so the highest r is the oldest.
                rows.push(job(&format!("{}", 1000 + r), n, format!("{}", 100 + r)));
            }
        }
        let mut i = crate::machines::tests::fleet();
        i.instant.insert(
            "waiting",
            series(
                rows.into_iter()
                    .map(|(m, v)| (m, Box::leak(v.into_boxed_str()) as &str))
                    .collect(),
            ),
        );
        i.derive();
        let g = &i.ci.glance;
        assert_eq!(g.waiting.len(), WAIT_RUNS);
        assert_eq!(g.waiting_more, 3);
        assert_eq!(g.waiting[0].pr, format!("{}", 1000 + WAIT_RUNS + 2));
        assert_eq!(
            (g.waiting[0].jobs, g.waiting[0].wait),
            (2, (100 + WAIT_RUNS + 2) as i64)
        );
        assert!(g.waiting.windows(2).all(|w| w[0].wait >= w[1].wait));
        // Negative control: with no waiting series there is no row and no more.
        let mut o = crate::machines::tests::fleet();
        o.derive();
        assert!(o.ci.glance.waiting.is_empty());
        assert_eq!(o.ci.glance.waiting_more, 0);
    }

    #[test]
    fn an_arc_runner_is_a_reported_scale_set_and_runner_and_an_id() {
        let pool = |name| Pool {
            name,
            forge: "",
            scope: "",
            labels: vec![],
        };
        let ps = vec![
            pool("arc-repo-dotfiles"),
            pool("arc-repo-dotfiles-pods"),
            pool("forgejo-runner"),
        ];
        let set = |r| arc_set(&ps, r);
        assert_eq!(
            set("arc-repo-dotfiles-runner-t8459").as_deref(),
            Some("arc-repo-dotfiles")
        );
        assert_eq!(
            set("arc-repo-dotfiles-pods-runner-x").as_deref(),
            Some("arc-repo-dotfiles-pods")
        );
        assert_eq!(
            set("forgejo-runner-7f2kq"),
            None,
            "a forgejo runner is no ARC runner"
        );
        assert_eq!(set("ms-a2-unity-pool-1"), None);
        assert_eq!(
            set("arc-gone-runner-x"),
            None,
            "a set the exporter does not report"
        );
    }

    #[test]
    fn a_matrix_job_folds_to_its_base_its_word_and_its_shard_count() {
        assert_eq!(
            matrix("fast tier (unit 11/24)"),
            ("fast tier".into(), "unit".into(), Some(24))
        );
        assert_eq!(
            matrix("Tests shard 2/3"),
            ("Tests shard".into(), String::new(), Some(3))
        );
        assert_eq!(
            matrix("PlayMode 1"),
            ("PlayMode 1".into(), String::new(), None)
        );
        assert_eq!(
            matrix("Build (game) 1/x"),
            ("Build (game) 1/x".into(), String::new(), None)
        );
    }

    /// ar-6081: a machine's work is one line per scale set, repo, ref and job, the shards of a
    /// matrix counted with their total, the longest one's time and the usual.
    #[test]
    fn work_folds_a_runs_shards_on_one_machine_the_most_first() {
        let row = |host: &str, set: &str, job: &str, ran: i64| Slot {
            host: host.into(),
            set: set.into(),
            pool: "repo".into(),
            state: "busy".into(),
            job: job.into(),
            repo: ".dotfiles".into(),
            pr: "3592".into(),
            ran: Some(ran),
            usual: Some(360),
            ..Default::default()
        };
        let rows = vec![
            row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 1/24)", 300),
            row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 2/24)", 400),
            row("ms-a2", "arc-repo-dotfiles", "fast tier (integ 1/6)", 100),
            row("ms-a2", "arc-repo-dotfiles", "fast tier (unit 3/24)", 200),
            row("tuf-b550", "arc-repo-dotfiles", "fast tier (unit 4/24)", 50),
            Slot {
                pool: "unity-build".into(),
                ..row("ms-a2", "", "Build", 10)
            },
            Slot {
                repo: "(not watched)".into(),
                ..row("ms-a2", "arc-repo-dotfiles", "-", 5)
            },
        ];
        let by = work_by_host(&rows);
        let ms: Vec<String> = by["ms-a2"]
            .iter()
            .map(|w| {
                format!(
                    "{} {} {} {:?} x{} {:?}",
                    w.set, w.job, w.unit, w.of, w.n, w.ran
                )
            })
            .collect();
        assert_eq!(
            ms,
            [
                "arc-repo-dotfiles fast tier unit Some(24) x3 Some(400)",
                "arc-repo-dotfiles   None x1 Some(5)",
                "arc-repo-dotfiles fast tier integ Some(6) x1 Some(100)",
                "unity-build Build  None x1 Some(10)",
            ]
        );
        assert_eq!(by["tuf-b550"][0].n, 1);
    }

    /// ar-6081: the Unity line is each Unity scale set's jobs of its maxRunners, the fixed build
    /// slots added to build, busy or idle; an offline slot is no capacity.
    #[test]
    fn the_unity_pool_is_its_scale_sets_running_of_max_plus_the_fixed_build_slots() {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        let build = "self-hosted,linux,unity-build,unity-full";
        i.instant.insert(
            "pools",
            series(vec![
                pool("arc-unity-test", "unity,arc-unity-test", "11"),
                pool("arc-unity-build", "arc-unity-build", "5"),
                pool("arc-org-light", "light", "23"),
            ]),
        );
        let job = |j: &str| json!({"repo": "game", "job_name": j});
        i.instant.insert(
            "runners",
            series(vec![
                runner(
                    "arc",
                    "arc-unity-test-runner-a1",
                    "running",
                    "600",
                    "",
                    job("PlayMode 1"),
                ),
                runner(
                    "arc",
                    "arc-unity-test-runner-a2",
                    "running",
                    "600",
                    "",
                    job("PlayMode 2"),
                ),
                runner(
                    "ms-a2",
                    "ms-a2-unity-pool-1",
                    "running",
                    "60",
                    build,
                    job("Build"),
                ),
                runner(
                    "tuf-b550",
                    "tuf-b550-unity-pool-1",
                    "idle",
                    "0",
                    build,
                    json!({}),
                ),
                runner(
                    "deskslim-1",
                    "deskslim-1-unity-pool-1",
                    "offline",
                    "0",
                    build,
                    json!({}),
                ),
            ]),
        );
        i.derive();
        let u = i.ci.glance.unity.clone().unwrap();
        let sets: Vec<(&str, u32, u32)> = u
            .sets
            .iter()
            .map(|s| (s.name.as_str(), s.running, s.max))
            .collect();
        assert_eq!(sets, [("build", 1, 7), ("test", 2, 11)]);
        assert_eq!((u.running, u.max), (3, 18));
        assert!(Infra::default().ci.glance.unity.is_none());
    }

    #[test]
    fn github_hosted_jobs_running_are_by_repo_the_most_first() {
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.instant.insert(
            "hosted",
            series(vec![
                (json!({"repo": "platform"}), "1"),
                (json!({"repo": "web"}), "3"),
            ]),
        );
        let h: Vec<(String, u32)> = hosted(&i).into_iter().map(|h| (h.repo, h.n)).collect();
        assert_eq!(h, [("web".into(), 3), ("platform".into(), 1)]);
    }

    /// ar-6081: the 1h and 5h pass rates are each kind's weighed by its count in the window, as
    /// the day's is, and the head prints each beside its count; a window no kind reports a pass
    /// for prints its count alone.
    #[test]
    fn the_1h_and_5h_pass_rates_are_weighed_by_each_kinds_count() {
        let mut i = crate::machines::tests::fleet();
        let cc = |n: &str, pool: &str, v: &'static str| (json!({"__name__": n, "pool": pool}), v);
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            cc("cc:pool_done_1h", "unity", "3"),
            cc("cc:pool_pass_ratio_1h", "unity", "1"),
            cc("cc:pool_done_1h", "macos", "1"),
            cc("cc:pool_pass_ratio_1h", "macos", "0"),
            cc("cc:pool_done_5h", "unity", "10"),
        ]));
        i.derive();
        let g = &i.ci.glance;
        assert_eq!((g.pass_1h, g.pass_5h), (Some(0.75), None));
        let head = g.head(|s| format!("{}m", s / 60));
        assert!(
            head.contains(", 4 done 1h (75% passed), 10 done 5h, "),
            "{head}"
        );
    }
}
