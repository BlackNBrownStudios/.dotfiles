//! Every job that runs on its own, in one list: queued, running, and what finished in the
//! window, each with its start, duration, result and a way to read its log.
//!
//! Sources, and where each one's truth lives (the one copy is `timer-runs.json` in hub's
//! cache dir, the timer runs already read from journald: `systemd.rs`):
//!
//! | source   | running / queued                         | finished                                        |
//! |----------|------------------------------------------|-------------------------------------------------|
//! | agentctl | `systemctl --user list-units agentctl@*`  | the run ledger `<state>/runs.jsonl` (agentctl)  |
//! | timer    | the same, for other timer-started units  | journald unit records (user journal retention)  |
//! | unity    | -                                        | `unity-test-runs/runs.tsv` (the slots ledger)   |
//! | tests    | `$XDG_RUNTIME_DIR/local-tests/<pid>`      | `local-tests/runs.tsv` (`tests/run-bats.sh`)    |
//! | k8s      | `kube_job_status_active`                  | `kube_job_status_*` (kube-state-metrics)        |
//!
//! CI runs are not jobs here: `builds` owns them (the Releases tab's Builds section), and
//! `Jobs::ci` is the count Infra shows that links there.
//!
//! A k8s Job's log is its pods' lines in Loki (`loki.rs`), read only when a row is opened.
//!
//! An unreadable source is named in `errors` and the rest still list: a run list judges nothing.

mod local;
pub mod log;
mod loki;
pub mod page;
mod remote;
pub(crate) mod systemd;

use std::path::PathBuf;

use crate::display::Shown;
use serde::{Deserialize, Serialize};

pub use log::read_log;

/// What one source collector returns: its jobs, and every problem it met. A source that
/// failed outright returns no jobs and one error; one that skipped a bad record keeps the
/// rest and says what it skipped.
type Got = (Vec<Job>, Vec<String>);

/// A ledger's text; a file that does not exist yet is empty, anything else unreadable is an error.
pub(crate) fn read_or_empty(p: &std::path::Path) -> Result<String, String> {
    agent_core::files::read_or_empty(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// How far back finished runs are listed by default. The exporter and journald both hold
/// about a day, so a longer window would only be longer for some sources.
pub const DEFAULT_WINDOW_SECS: i64 = 24 * 3600;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Agentctl,
    Timer,
    Unity,
    /// Local test suites a session runs on this machine (bats, through `tests/run-bats.sh`).
    Tests,
    K8s,
}

impl Source {
    pub const ALL: [Source; 5] = [
        Source::Agentctl,
        Source::Timer,
        Source::Unity,
        Source::Tests,
        Source::K8s,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Source::Agentctl => "agentctl",
            Source::Timer => "timer",
            Source::Unity => "unity",
            Source::Tests => "tests",
            Source::K8s => "k8s",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Queued,
    Done,
}

/// Where a run's output is, resolved to a path or a command only by `read_log`, which checks
/// every field: a reference may come back from a browser.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LogRef {
    /// An agentctl runner's `<name>.stdout.log` and `.stderr.log`, between byte offsets. `None`
    /// as the end means "to the end of the file": the run is still going. `ran` is when a finished
    /// run started and finished, which finds its bytes once the logs have rotated.
    Runner {
        name: String,
        out: (u64, Option<u64>),
        err: (u64, Option<u64>),
        #[serde(default)]
        ran: Option<(i64, i64)>,
    },
    /// One systemd invocation in the user journal.
    Journal { invocation: String },
    /// A GitHub Actions run or job, by its URL.
    Gh { url: String, done: bool },
    /// One job of a Forgejo run, by the run's index in its repo and the job's index on its page:
    /// `schedules-sync job-log` reads it from the run page, the one Forgejo reader.
    Forgejo { repo: String, run: u64, job: u64 },
    /// A k8s Job's pod logs in Loki, from its start to its end (None: to now).
    K8s {
        ns: String,
        job: String,
        from: i64,
        to: Option<i64>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Job {
    pub source: Source,
    /// The runner, timer, workflow or gate the run is of: what `job=` names.
    #[serde(rename = "name")]
    pub job: String,
    pub state: State,
    /// Done only: true passed, false failed, None neither (cancelled, blocked, skipped).
    pub ok: Option<bool>,
    /// The source's own word for how it ended: WORKED, success, timeout, pass, failure.
    pub result: String,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    /// How long it ran, or for a queued job how long it has waited.
    pub secs: Option<i64>,
    /// One line of context: branch, project, worktree.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub detail: Shown,
    /// The machine it ran on, where the source says (a Unity gate's `host` label); blank for the
    /// rest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<LogRef>,
    /// Runs of this job in the window that this row stands for (see `collapse`); 1 for a row
    /// that is one run.
    pub runs: u32,
}

impl Job {
    pub fn new(source: Source, name: impl Into<String>, state: State) -> Job {
        Job {
            source,
            job: name.into(),
            state,
            ok: None,
            result: String::new(),
            started: None,
            finished: None,
            secs: None,
            detail: Shown::default(),
            host: String::new(),
            url: None,
            log: None,
            runs: 1,
        }
    }
}

impl Job {
    /// Whether the Schedules tab has a row for this job, by its name: agentctl runners and timers.
    pub fn scheduled(&self) -> bool {
        matches!(self.source, Source::Agentctl | Source::Timer)
    }

    /// Every run of this job, as Jobs lists them: its history, which Jobs keeps.
    pub fn history(&self) -> crate::links::Link {
        crate::links::Link::to(crate::links::Kind::Job, self.job.clone())
    }
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Queued => "waiting",
            State::Done => "done",
        }
    }
}

/// The Jobs table on both surfaces: Infra's Jobs section in the hub and on agent-web.
impl crate::table::Row for Job {
    const COLUMNS: &'static [&'static str] = &[
        "state", "source", "name", "runs", "started", "took", "result", "host", "detail",
    ];
    const STATES: &'static [&'static str] = &["all", "running", "waiting", "done", "failed"];
    const FACETS: &'static [&'static str] = &["state", "source", "result", "host"];
    const KEY: &'static [&'static str] = &["source", "name"];
    const SUMS: &'static [(&'static str, crate::table::Sum)] = &[
        ("runs", crate::table::Sum::Count),
        ("took", crate::table::Sum::Secs),
    ];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["state", "started", "result"];
    const STATUS: &'static str = "state";
    const LEGEND: &'static [(&'static str, &'static str)] = crate::vocab::JOBS;

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: &str| Val::Text(s.to_string());
        let num = |n: Option<i64>| n.map_or(Val::None, |n| Val::Num(n as f64));
        match col {
            "state" => text(self.state.name()),
            "source" => text(self.source.name()),
            "name" => text(&self.job),
            "runs" => Val::Num(f64::from(self.runs)),
            "started" => num(self.started),
            "took" => num(self.secs),
            "result" => Val::word(&self.result),
            "detail" => text(self.detail.full()),
            "host" => Val::word(&self.host),
            _ => Val::None,
        }
    }

    /// The name opens the job's Schedules row, where its last and next run are (a runner or a
    /// timer has one); a job with no schedule opens its runs. The host opens its machine.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        match col {
            "name" if self.scheduled() => Some(Link::to(Kind::Schedule, self.job.clone())),
            "name" => Some(self.history()),
            "host" if !self.host.is_empty() => Some(Link::to(Kind::Machine, self.host.clone())),
            _ => None,
        }
    }

    /// A row that stands for several runs links to all of them: `history`.
    fn extra_links(&self) -> Vec<(&'static str, crate::links::Link)> {
        if self.runs > 1 {
            vec![("history", self.history())]
        } else {
            Vec::new()
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "failed" => self.ok == Some(false),
            s => self.state.name() == s,
        }
    }
    /// A bare word searches what the row says, not its state, which the chips filter.
    fn text(&self) -> String {
        [
            self.job.as_str(),
            self.detail.full(),
            &self.host,
            &self.result,
            self.source.name(),
        ]
        .join("\n")
        .to_lowercase()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Jobs {
    /// When this was collected, unix seconds.
    pub at: i64,
    pub window_secs: i64,
    pub jobs: Vec<Job>,
    /// `<source>: <why>` for each source that could not be read.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<crate::display::Shown>,
    /// How CI runs divide, for the line Infra shows in place of their rows; it links to the
    /// Releases tab's Builds section, which owns them. None when the ledger could not be read.
    pub ci: Option<crate::builds::Counts>,
}

/// Where the file-backed sources live. Each honours the variable its own writer reads, so a
/// relocated install moves the writer and this reader together.
#[derive(Clone, Debug)]
pub struct Paths {
    /// agentctl's state dir: `runs.jsonl`, `<name>.std{out,err}.log`, `<name>/log-mark`.
    pub agentctl: PathBuf,
    pub unity_runs: PathBuf,
    /// The local test-run ledger and the dir of runs live now, both written by `tests/run-bats.sh`.
    pub test_runs: PathBuf,
    pub test_live: PathBuf,
    /// Hub's cache dir: finished GitHub logs once fetched, the timer runs read from journald.
    pub cache: PathBuf,
    /// The CI run ledger the Infra head counts.
    pub builds: crate::builds::Paths,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = agent_core::paths::home_or_empty();
        let env = |k: &str| {
            std::env::var(k)
                .ok()
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let state = agent_core::paths::state_home();
        let agentctl = env("AGENTCTL_STATE_DIR").unwrap_or_else(|| state.join("agentctl"));
        Paths {
            unity_runs: env("UNITY_RUN_LEDGER")
                .unwrap_or_else(|| state.join("unity-test-runs/runs.tsv")),
            test_runs: env("LOCAL_TESTS_LEDGER")
                .unwrap_or_else(|| state.join("local-tests/runs.tsv")),
            test_live: env("LOCAL_TESTS_LIVE").unwrap_or_else(|| {
                env("XDG_RUNTIME_DIR")
                    .unwrap_or_else(|| PathBuf::from("/tmp"))
                    .join("local-tests")
            }),
            cache: env("XDG_CACHE_HOME")
                .unwrap_or_else(|| home.join(".cache"))
                .join("hub"),
            agentctl,
            builds: crate::builds::Paths::from_env(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub window_secs: i64,
    /// Every run of this one job, none folded: the history behind one row.
    pub job: Option<String>,
    pub sources: Vec<Source>,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            window_secs: DEFAULT_WINDOW_SECS,
            job: None,
            sources: Source::ALL.to_vec(),
        }
    }
}

/// Epoch seconds now: agent-core's one clock.
pub use agent_core::now;

/// agentctl's runs that finished since `since` plus its running units, each run with its
/// next timer start: the Jobs tab's agentctl source, unfolded.
pub fn agentctl_runs(paths: &Paths, since: i64) -> (Vec<Job>, Vec<String>) {
    systemd::agentctl(paths, since, now())
}

/// Every timer-started unit's runs since `since`, none folded.
pub(crate) fn timer_runs(paths: &Paths, since: i64, at: i64) -> (Vec<Job>, Vec<String>) {
    systemd::timers(paths, since, at)
}

/// Every CronJob's Jobs since `since`, none folded.
pub(crate) fn k8s_runs(at: i64, since: i64) -> (Vec<Job>, Vec<String>) {
    remote::k8s(at, since)
}

/// The run ledger's text as runs, and how many lines could not be read.
pub fn parse_agentctl_ledger(text: &str, since: i64) -> (Vec<Job>, usize) {
    systemd::parse_ledger(text, since)
}

/// Each active user timer's next start, unix seconds, keyed by the unit it starts
/// (`agentctl@<name>.service`); a stopped timer is not listed. 0 when systemd names no next start,
/// as it does while that unit is running.
pub fn timer_starts() -> Result<std::collections::HashMap<String, i64>, String> {
    systemd::active_timers_next(log::run)
}

/// The Jobs search that lists the local Unity gates that failed: the one query Runners' Local Unity
/// line counts and links to, so its count is this view's count.
pub const UNITY_FAILED: &str = "source:unity result:fail result:timeout result:error";

/// Runners' Local Unity line: the failed local gates of `DEFAULT_WINDOW_SECS`, counted from the
/// run ledger, the one home of a gate that ran on a workstation (it never reaches GitHub), and
/// linked to the Jobs view of them. An unreadable ledger says `not read`, never zero.
pub fn unity_failed_line(paths: &Paths, at: i64) -> crate::count_line::CountLine {
    let (jobs, errs) = local::unity(paths, at - DEFAULT_WINDOW_SECS);
    unity_line(&jobs, &errs)
}

/// The Local Unity line of a ledger not read (yet, or at all): `not read`, still linking its
/// failures on Jobs.
pub fn unity_unread() -> crate::count_line::CountLine {
    crate::count_line::CountLine::unread("Local Unity", unity_link())
}

fn unity_link() -> crate::links::Link {
    crate::links::Link::to(crate::links::Kind::JobsView, UNITY_FAILED)
}

fn unity_line(jobs: &[Job], errs: &[String]) -> crate::count_line::CountLine {
    use crate::count_line::CountLine;
    // A skipped line is a partial read; an error with nothing read is the ledger itself failing.
    if jobs.is_empty() && !errs.is_empty() {
        return unity_unread();
    }
    let view = crate::table::View::new::<Job>(UNITY_FAILED, "", "", "");
    let n = view.apply(jobs).len();
    let level = if n > 0 {
        crate::vocab::Level::Bad
    } else {
        crate::vocab::Level::Ok
    };
    CountLine::new("Local Unity", n, "failed in 24h", level, unity_link())
}

/// Collect every source in parallel: the slow ones are network (Prometheus) and journald.
pub fn collect(paths: &Paths, opts: &Opts) -> Jobs {
    let at = now();
    let since = at - opts.window_secs;
    let mut out = Jobs {
        at,
        window_secs: opts.window_secs,
        ..Default::default()
    };
    let results: Vec<(Source, Got)> = std::thread::scope(|s| {
        let handles: Vec<_> = opts
            .sources
            .iter()
            .map(|&src| {
                s.spawn(move || {
                    let got = match src {
                        Source::Agentctl => systemd::agentctl(paths, since, at),
                        Source::Timer => systemd::timers(paths, since, at),
                        Source::Unity => {
                            let (mut j, mut e) = local::unity(paths, since);
                            let (g, ge) = remote::gates(at);
                            j.extend(g);
                            e.extend(ge);
                            (j, e)
                        }
                        Source::Tests => local::tests(paths, since, at),
                        Source::K8s => remote::k8s(at, since),
                    };
                    (src, got)
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&opts.sources)
            .map(|(h, &src)| h.join().unwrap_or((src, (vec![], vec!["panicked".into()]))))
            .collect()
    });
    for (src, (jobs, errs)) in results {
        out.jobs.extend(jobs);
        out.errors.extend(
            errs.into_iter()
                .map(|e| crate::display::Shown::note(&format!("{}: {e}", src.name()))),
        );
    }
    if let Some(n) = &opts.job {
        out.jobs.retain(|j| &j.job == n);
    } else {
        out.jobs = collapse(std::mem::take(&mut out.jobs));
    }
    sort(&mut out.jobs);
    // The CI line belongs to the whole list: a source filter or one job's history has none.
    if opts.job.is_none() && opts.sources.len() == Source::ALL.len() {
        let builds = crate::builds::read(&paths.builds, None, at);
        out.ci = Some(builds.counts);
        let ci =
            |e: &crate::display::Shown| crate::display::Shown::note(&format!("ci: {}", e.full()));
        out.errors.extend(builds.errors.iter().map(ci));
    }
    out
}

/// A heartbeat timer runs 1440 times a day and would bury everything else. For the
/// systemd-started sources, each job keeps one row for its latest run (counting the rest in
/// `runs`) plus a row for every run that did not pass, so a failure is never folded away.
/// K8s, unity and tests runs are each their own piece of work and stay one row per run.
pub fn collapse(jobs: Vec<Job>) -> Vec<Job> {
    use std::collections::HashMap;
    let foldable =
        |j: &Job| matches!(j.source, Source::Agentctl | Source::Timer) && j.state == State::Done;
    let mut latest: HashMap<(Source, String), usize> = HashMap::new();
    let mut counts: HashMap<(Source, String), u32> = HashMap::new();
    for (i, j) in jobs.iter().enumerate() {
        if !foldable(j) {
            continue;
        }
        let k = (j.source, j.job.clone());
        *counts.entry(k.clone()).or_default() += 1;
        let e = latest.entry(k).or_insert(i);
        if j.finished > jobs[*e].finished {
            *e = i;
        }
    }
    let keep: std::collections::HashSet<usize> = latest.values().copied().collect();
    jobs.into_iter()
        .enumerate()
        .filter(|(i, j)| !foldable(j) || keep.contains(i) || j.ok == Some(false))
        .map(|(i, mut j)| {
            if keep.contains(&i) {
                j.runs = counts[&(j.source, j.job.clone())];
            }
            j
        })
        .collect()
}

/// Running first (newest start first), then queued (longest wait first), then finished
/// (newest first).
pub fn sort(jobs: &mut [Job]) {
    jobs.sort_by(|a, b| {
        a.state.cmp(&b.state).then_with(|| match a.state {
            State::Running => b.started.cmp(&a.started),
            State::Queued => b.secs.cmp(&a.secs),
            State::Done => b.finished.cmp(&a.finished),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(src: Source, name: &str, fin: i64, ok: bool) -> Job {
        let mut j = Job::new(src, name, State::Done);
        j.finished = Some(fin);
        j.ok = Some(ok);
        j
    }

    /// A unity ledger over `NOW`: a failed gate, a pass, a timeout (a failure, whatever its word) and an
    /// old failure outside the window.
    fn unity_ledger(now: i64) -> String {
        [
            format!(
                "{}\t{}\tfail\tEditMode\twt1\tfeat/a\tgame",
                now - 60,
                now - 120
            ),
            format!(
                "{}\t{}\tpass\tEditMode\twt1\tfeat/a\tgame",
                now - 30,
                now - 90
            ),
            format!(
                "{}\t{}\ttimeout\tPlayMode\twt2\tfeat/b\tgame",
                now - 20,
                now - 80
            ),
            format!(
                "{}\t{}\tfail\tEditMode\twt3\tfeat/c\tgame",
                now - 90_000,
                now - 90_100
            ),
        ]
        .join("\n")
    }

    #[test]
    fn the_local_unity_count_is_the_jobs_view_of_failed_unity_runs_over_24h() {
        let now = 1_000_000;
        let dir = std::env::temp_dir().join(format!("hub-unity-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("unity.tsv"), unity_ledger(now)).unwrap();
        let paths = Paths {
            unity_runs: dir.join("unity.tsv"),
            ..Paths::from_env()
        };
        let line = unity_failed_line(&paths, now);
        // The Jobs tab's own read and query: what the line links to lists as many rows.
        let (jobs, _) = local::unity(&paths, now - DEFAULT_WINDOW_SECS);
        // agent-web keeps the Jobs read across a restart, so a whole read reads back.
        let read = Jobs {
            at: now,
            window_secs: DEFAULT_WINDOW_SECS,
            jobs: jobs.clone(),
            errors: vec![crate::display::Shown::note("k8s: down")],
            ci: Some(crate::builds::Counts {
                total: 3,
                red: 1,
                ..Default::default()
            }),
        };
        let mut read = read;
        read.jobs[0].log = Some(LogRef::Runner {
            name: "dream".into(),
            out: (0, None),
            err: (4, Some(9)),
            ran: Some((1, 2)),
        });
        crate::assert_reads_back(&read);
        let listed = crate::table::View::new::<Job>(UNITY_FAILED, "", "", "")
            .apply(&jobs)
            .len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            listed, 2,
            "the fail and the timeout list; the pass and the old failure do not"
        );
        assert_eq!(line.n, Some(listed));
        assert_eq!(line.says, "Local Unity: 2 failed in 24h");
        assert_eq!(
            line.href,
            "#infra/jobs?q=source%3Aunity%20result%3Afail%20result%3Atimeout%20result%3Aerror"
        );
        assert_eq!(line.level, crate::vocab::Level::Bad);
    }

    #[test]
    fn an_unreadable_unity_ledger_says_not_read_never_zero() {
        // A directory where the ledger should be is a read error, not an absent file.
        let dir = std::env::temp_dir().join(format!("hub-unity-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = Paths {
            unity_runs: dir.clone(),
            ..Paths::from_env()
        };
        let line = unity_failed_line(&paths, 1_000_000);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(line.says, "Local Unity: not read");
        assert_eq!(line.n, None);
        // An absent ledger is a quiet host: zero, said as zero.
        let none = Paths {
            unity_runs: "/nonexistent/unity.tsv".into(),
            ..Paths::from_env()
        };
        assert_eq!(unity_failed_line(&none, 1_000_000).n, Some(0));
    }

    #[test]
    fn a_job_opens_its_runs_and_the_machine_it_ran_on() {
        use crate::links::{Kind, Link};
        use crate::table::Row;
        let mut j = done(Source::Unity, "pg-agent-9 EditMode", 100, true);
        assert_eq!(
            j.link("name"),
            Some(Link::to(Kind::Job, "pg-agent-9 EditMode"))
        );
        assert_eq!(j.link("host"), None, "no host, no link");
        // A runner's name opens its Schedules row (last and next); its runs stay one link away.
        let r = done(Source::Agentctl, "dream", 100, true);
        assert_eq!(r.link("name"), Some(Link::to(Kind::Schedule, "dream")));
        assert_eq!(r.history(), Link::to(Kind::Job, "dream"));
        j.host = "workstation".into();
        assert_eq!(j.link("host"), Some(Link::to(Kind::Machine, "workstation")));
        let v = crate::table::View::new::<Job>("host:=workstation", "", "", "");
        assert_eq!(v.apply(std::slice::from_ref(&j)).len(), 1);
    }

    #[test]
    fn collapse_keeps_the_latest_and_every_failure() {
        let jobs = vec![
            done(Source::Timer, "pulse", 100, true),
            done(Source::Timer, "pulse", 300, true),
            done(Source::Timer, "pulse", 200, false),
            done(Source::Unity, "gate", 100, true),
            done(Source::Unity, "gate", 200, true),
        ];
        let out = collapse(jobs);
        let pulse: Vec<_> = out.iter().filter(|j| j.job == "pulse").collect();
        assert_eq!(pulse.len(), 2, "latest + the failure");
        let latest = pulse.iter().find(|j| j.finished == Some(300)).unwrap();
        assert_eq!(latest.runs, 3);
        assert!(pulse.iter().any(|j| j.ok == Some(false)));
        assert_eq!(
            out.iter().filter(|j| j.job == "gate").count(),
            2,
            "unity runs are never folded"
        );
    }

    #[test]
    fn collapse_leaves_running_rows_alone() {
        let mut r = Job::new(Source::Agentctl, "sentinel", State::Running);
        r.started = Some(5);
        let out = collapse(vec![r.clone(), done(Source::Agentctl, "sentinel", 4, true)]);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn sort_is_running_queued_done() {
        let mut q = Job::new(Source::Unity, "q", State::Queued);
        q.secs = Some(10);
        let mut r = Job::new(Source::Unity, "r", State::Running);
        r.started = Some(1);
        let mut v = vec![
            done(Source::Unity, "old", 1, true),
            q,
            done(Source::Unity, "new", 9, true),
            r,
        ];
        sort(&mut v);
        let names: Vec<_> = v.iter().map(|j| j.job.as_str()).collect();
        assert_eq!(names, ["r", "q", "new", "old"]);
    }

    #[test]
    fn a_bare_word_searches_what_a_job_says_not_its_state() {
        use crate::table::View;
        let jobs = vec![
            Job::new(Source::Unity, "gate", State::Done),
            Job::new(Source::Agentctl, "done-check", State::Running),
        ];
        let v = View::new::<Job>("done", "", "", "");
        assert_eq!(v.apply(&jobs).len(), 1, "state is the chips' to filter");
        let v = View::new::<Job>("source:ag", "", "", "");
        let fs = v.facets(&jobs);
        let f = fs.iter().find(|f| f.key == "source").unwrap();
        assert_eq!(f.on, ["ag"]);
        assert!(
            f.values.iter().any(|x| x.facet_value == "ag" && x.n == 1),
            "a prefix is its own option"
        );
    }
}
