//! One CI run opened on Infra's CI runs (or Releases' Release runs), both surfaces: its jobs and
//! their steps, from `schedules-sync`'s job archive joined to the run ledger on `RunKey`.
//! `builds::detail` reads it only when a run is opened (docs/dashboards.md rule 10), and only from
//! local files, so neither a list render nor an open asks GitHub anything, and a complete record
//! is never fetched again. A job is priced by `schedules-sync` (`.config/ci/run-classes.toml`
//! `[[kind]]` and `[rate]`) and read here as written: this file never prices one. A job
//! with minutes and no rate shows its minutes, never $0 (`cost_text`).
//!
//! | fact                    | home                                                              |
//! |-------------------------|-------------------------------------------------------------------|
//! | the jobs and steps      | `$SCHEDULES_JOBS_LEDGER`, else `<state>/ci/jobs.jsonl`; last line per key |
//! | the run's own fields    | the run ledger (`builds`), joined on forge, repo, run id, attempt  |
//! | a job's kind, minutes, $ | the same archive line, written by `schedules-sync` (`kind`, `billed_min`, `cost_usd`) |
//! | the run's class         | the run ledger row's `class` (`Run::class`)                        |

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::builds::{Run, RunKey};
use crate::display::Shown;
use crate::table::{Row, Sum, Val};

/// A run that finished this recently may still get its jobs from the next 10-minute import.
pub const PENDING_SECS: i64 = 1200;

/// One line of the job archive: every job of one attempt of one run.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Record {
    pub forge: String,
    pub repo: String,
    pub run_id: u64,
    pub attempt: u32,
    /// `exporter` or `github`: who collected it.
    pub source: String,
    /// False when the fetch was interrupted: the jobs are only some of the run's.
    pub complete: bool,
    pub fetched_at: String,
    pub jobs: Vec<Job>,
}

impl Record {
    pub fn key(&self) -> RunKey {
        RunKey {
            forge: self.forge.clone(),
            repo: self.repo.clone(),
            id: self.run_id,
            attempt: self.attempt,
        }
    }
}

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Job {
    pub id: u64,
    /// The job's name in its workflow, the key its row and log are found by.
    #[serde(rename = "name")]
    pub job: String,
    /// `queued`, `in_progress` or `completed`: the job API's; the archive may not carry it.
    pub status: Option<String>,
    /// The job API's `conclusion` (`success`, `failure`, ...); none while it runs.
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    pub runner_name: Option<String>,
    pub labels: Vec<String>,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    /// The job's page: `url` in the archive, `html_url` from the job API.
    #[serde(alias = "html_url")]
    pub url: Option<String>,
    pub steps: Vec<Step>,
    /// Minutes `schedules-sync` billed it, each job rounded up to a whole one; none when its end
    /// is not known or the archive has not priced it yet (a job read live).
    pub billed_min: Option<f64>,
    /// `billed_min` times its kind's rate; none when either is unknown.
    pub cost_usd: Option<f64>,
}

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Step {
    pub number: u32,
    /// The step's name in its job, the key a failing step is named by.
    #[serde(rename = "name")]
    pub step: String,
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

pub(crate) fn ts(s: &Option<String>) -> Option<i64> {
    s.as_deref().and_then(crate::fleet::ts)
}

/// Seconds from `a` to `b`, when both are known.
pub(crate) fn span(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    Some((b? - a?).max(0))
}

/// The archive's records, each key once as its last line wrote it. `want` is a cheap test on the
/// raw line, so an open parses only the lines that can be its run. A last line that does not
/// parse is a write still in progress and is skipped silently; any other is counted.
pub fn archive(text: &str, want: impl Fn(&str) -> bool) -> (HashMap<RunKey, Record>, usize) {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out = HashMap::new();
    let mut bad = 0;
    for (i, line) in lines.iter().enumerate() {
        if !want(line) {
            continue;
        }
        match serde_json::from_str::<Record>(line) {
            Ok(r) => {
                out.insert(r.key(), r);
            }
            Err(_) if i + 1 == lines.len() => {}
            Err(_) => bad += 1,
        }
    }
    (out, bad)
}

/// A duration as the open run reads it: `12s`, `21m`, `1m24`, `1h42`.
pub fn took_text(secs: Option<i64>) -> String {
    match secs {
        None => "-".into(),
        Some(s) if s < 60 => format!("{}s", s.max(0)),
        Some(s) if s < 3600 && s % 60 == 0 => format!("{}m", s / 60),
        Some(s) if s < 3600 => format!("{}m{:02}", s / 60, s % 60),
        Some(s) => format!("{}h{:02}", s / 3600, s % 3600 / 60),
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct StepRow {
    #[serde(rename = "name")]
    pub step: String,
    #[serde(rename = "conclusion")]
    pub result: String,
    pub took: Option<i64>,
}

/// One job of the opened run, with the words its row draws.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct JobRow {
    #[serde(rename = "name")]
    pub job: String,
    /// The job's conclusion, empty while it runs; the JSON keeps `conclusion`.
    #[serde(rename = "conclusion")]
    pub result: String,
    /// The kind of slot it asked for (`pool`, `light`, `forgejo`), `hosted`, or `-` unrun.
    pub class: String,
    /// Created to started.
    pub wait: Option<i64>,
    /// Started to completed.
    pub took: Option<i64>,
    pub wait_text: Shown,
    pub took_text: Shown,
    /// The runner's name, or `github-hosted`.
    pub runner: String,
    /// Minutes billed and their price (`cost_text`), as `schedules-sync` wrote them.
    pub billed_min: Option<f64>,
    pub cost_usd: Option<f64>,
    /// `$0.02`, `12m no rate` (minutes with no price), or `-` (not known).
    pub cost_text: Shown,
    pub url: String,
    pub steps: Vec<StepRow>,
    /// `checkout 2s, submodules 11s, PlayMode 43m10`.
    pub steps_text: Shown,
}

/// A conclusion the Jobs and Last runs tables' `failed` chip holds: a failure, a time-out, a
/// cancel or a run that never started.
pub fn failed(conclusion: &str) -> bool {
    agent_core::ci::failed(conclusion) || conclusion == "cancelled"
}

impl JobRow {
    /// Its conclusion, or `running` while it has none, as the page words it.
    fn result_word(&self) -> &str {
        if self.result.is_empty() {
            "running"
        } else {
            &self.result
        }
    }
}

/// A job is the opened run's Jobs table (`hub_core::table`): agent-web serves it under the `j` view
/// keys of `/api/builds/detail`. It keeps the workflow's own order until a header is clicked.
impl Row for JobRow {
    const COLUMNS: &'static [&'static str] =
        &["job", "result", "class", "wait", "took", "cost", "runner"];
    /// `failed` is a failure, a time-out or a cancel; `running` has no conclusion yet.
    const STATES: &'static [&'static str] = &["all", "failed", "running", "passed"];
    const FACETS: &'static [&'static str] = &["result", "class"];
    const KEY: &'static [&'static str] = &["job"];
    const SUMS: &'static [(&'static str, Sum)] =
        &[("wait", Sum::Secs), ("took", Sum::Secs), ("cost", Sum::Usd)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "job";
    const GLANCE: &'static [&'static str] = &["result", "took", "cost"];
    const STATUS: &'static str = "result";

    fn val(&self, col: &str) -> Val {
        let secs = |s: Option<i64>| Val::from(s.map(|s| s as f64));
        match col {
            "job" => Val::word(&self.job),
            "result" => Val::word(self.result_word()),
            "class" => Val::word(&self.class),
            "wait" => secs(self.wait),
            "took" => secs(self.took),
            "cost" => Val::from(self.cost_usd),
            "runner" => Val::word(&self.runner),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "failed" => failed(&self.result),
            "running" => self.result.is_empty(),
            "passed" => self.result == "success",
            _ => true,
        }
    }

    /// A bare word finds a job by its steps too (`PlayMode`).
    fn text(&self) -> String {
        [
            self.job.as_str(),
            &self.result,
            &self.class,
            &self.runner,
            self.steps_text.full(),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// The opened run: the header, the jobs table and its folds.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct RunDetail {
    pub key: RunKey,
    pub workflow: String,
    pub state: String,
    pub url: String,
    /// Submitted to the last job's end.
    pub end_to_end: Option<i64>,
    /// Submitted to the first job's start.
    pub before_first_job: Option<i64>,
    /// Every job's run time added up.
    pub runner_time: i64,
    /// The run's class from its ledger row (`gate`, `full`, `unclassed`, ...).
    pub class: String,
    /// Billed minutes added up over the jobs that have them.
    pub billed_min: f64,
    /// The price of the jobs that have one; none when no job has.
    pub cost_usd: Option<f64>,
    /// Billed minutes of the jobs with minutes and no price.
    pub unpriced_min: f64,
    /// `$0.03`, `$0.03 + 12m no rate`, `12m no rate` or `-`: never $0 for a run nothing priced.
    pub cost_text: Shown,
    /// `live`, `complete`, `partial`, `pending` or `unavailable`; the JSON keeps `coverage`.
    #[serde(rename = "coverage")]
    pub coverage_state: String,
    pub coverage_text: Shown,
    pub jobs: Vec<JobRow>,
    /// Every attempt of this run in the ledger, this one included.
    pub attempts: Vec<u32>,
    /// `#42871773354 Tests (affected)  red  46m`.
    pub title: Shown,
    /// `end to end 46m | before first job 2m | runner time 1h42 | class gate | cost $0.82 | tested a1b2c3 | complete`.
    pub header: Shown,
    /// The run page's sections, filled when the run is opened (`builds::detail`).
    pub page: Option<crate::run_page::Page>,
}

pub(crate) fn short_sha(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

/// A GitHub-hosted runner, told by the name GitHub gives every one, never by the labels: the
/// archive's self-hosted Unity jobs carry `unity` and `unity-gate` with no `self-hosted`.
pub(crate) fn hosted(runner: &str) -> bool {
    runner.starts_with("GitHub Actions")
}

/// What kind of slot a job ran on, from the cap labels the job asked for: the class half of `pool/owned`.
/// A runner or host name is not a cap, so neither is read here (hc-652).
fn kind_of(j: &Job) -> String {
    let has = |w: &str| j.labels.iter().any(|l| l.eq_ignore_ascii_case(w));
    if let Some(k) = ["light", "heavy", "forgejo"].into_iter().find(|k| has(k)) {
        k.into()
    } else if j
        .labels
        .iter()
        .any(|l| l.to_lowercase().starts_with("unity"))
    {
        "pool".into()
    } else {
        j.labels
            .iter()
            .find(|l| {
                !matches!(
                    l.to_lowercase().as_str(),
                    "self-hosted" | "linux" | "x64" | "arm64"
                )
            })
            .cloned()
            .unwrap_or_else(|| "runner".into())
    }
}

/// What a set of billed minutes and their price read as: the price when there is one, else the
/// minutes with `no rate`, else `-`. Both halves of a mix are said (`$0.03 + 12m no rate`), so an
/// unpriced minute is never counted as $0 (the plan's negative control).
pub fn money_text(cost_usd: Option<f64>, unpriced_min: f64) -> String {
    let rest = (unpriced_min > 0.0).then(|| format!("{} no rate", mins_text(unpriced_min)));
    match (cost_usd, rest) {
        (Some(c), Some(r)) => format!("{} + {r}", agent_core::fmt::usd(c)),
        (Some(c), None) => agent_core::fmt::usd(c),
        (None, Some(r)) => r,
        (None, None) => "-".into(),
    }
}

fn mins_text(m: f64) -> String {
    format!("{}m", m.round() as i64)
}

/// One job's cost cell: its price, its minutes when it has no rate, `-` when its end is unknown.
fn cost_text(billed_min: Option<f64>, cost_usd: Option<f64>) -> String {
    match (billed_min, cost_usd) {
        (None, None) => "-".into(),
        (None, Some(c)) => agent_core::fmt::usd(c),
        (Some(m), None) => money_text(None, m),
        (Some(_), Some(c)) => money_text(Some(c), 0.0),
    }
}

fn job_row(j: &Job) -> JobRow {
    let runner = j.runner_name.clone().unwrap_or_default();
    let (created, started, completed) = (ts(&j.created_at), ts(&j.started_at), ts(&j.completed_at));
    let took = span(started, completed);
    let is_hosted = hosted(&runner);
    let class = if runner.is_empty() {
        "-".to_string()
    } else if is_hosted {
        "hosted".into()
    } else {
        kind_of(j)
    };
    let steps: Vec<StepRow> = j
        .steps
        .iter()
        .map(|s| StepRow {
            step: s.step.clone(),
            result: s.result.clone().unwrap_or_default(),
            took: span(ts(&s.started_at), ts(&s.completed_at)),
        })
        .collect();
    let steps_text = steps
        .iter()
        .map(|s| format!("{} {}", s.step, took_text(s.took)))
        .collect::<Vec<_>>()
        .join(", ");
    let wait = span(created, started);
    JobRow {
        job: j.job.clone(),
        result: j.result.clone().unwrap_or_default(),
        class,
        wait,
        took,
        wait_text: Shown::note(&took_text(wait)),
        took_text: Shown::note(&took_text(took)),
        runner: if is_hosted {
            "github-hosted".into()
        } else {
            runner
        },
        billed_min: j.billed_min,
        cost_usd: j.cost_usd,
        cost_text: Shown::note(&cost_text(j.billed_min, j.cost_usd)),
        url: j.url.clone().unwrap_or_default(),
        steps,
        steps_text: Shown::note(&steps_text),
    }
}

/// The opened run from its ledger row and its archive record (if any).
pub fn build(run: &Run, rec: Option<&Record>, attempts: Vec<u32>, now: i64) -> RunDetail {
    let jobs: Vec<&Job> = rec.map(|r| r.jobs.iter().collect()).unwrap_or_default();
    let rows: Vec<JobRow> = jobs.iter().map(|j| job_row(j)).collect();
    let created = crate::fleet::ts(&run.created_at);
    let first = jobs.iter().filter_map(|j| ts(&j.started_at)).min();
    let last = jobs.iter().filter_map(|j| ts(&j.completed_at)).max();
    let runner_time = rows.iter().filter_map(|r| r.took).sum();
    let billed_min: f64 = rows.iter().filter_map(|r| r.billed_min).sum();
    let priced: Vec<f64> = rows.iter().filter_map(|r| r.cost_usd).collect();
    let cost_usd = (!priced.is_empty()).then(|| priced.iter().sum());
    let unpriced_min: f64 = rows
        .iter()
        .filter(|r| r.cost_usd.is_none())
        .filter_map(|r| r.billed_min)
        .sum();
    let cost_line = money_text(cost_usd, unpriced_min);
    let class = run.class_label().to_string();
    let ended = run.ended_at.as_deref().and_then(crate::fleet::ts);
    let (coverage, coverage_text) = match rec {
        Some(r) if r.source == crate::run_page::LIVE_SOURCE => (
            "live",
            format!(
                "live: {} jobs read from GitHub when opened, fetched {}; the next 10-minute import archives them",
                r.jobs.len(),
                r.fetched_at
            ),
        ),
        Some(r) if r.complete => (
            "complete",
            format!(
                "complete: {} jobs from {}, fetched {}",
                r.jobs.len(),
                r.source,
                r.fetched_at
            ),
        ),
        Some(r) => (
            "partial",
            format!(
                "partial: the fetch was interrupted, {} jobs read from {}, fetched {}",
                r.jobs.len(),
                r.source,
                r.fetched_at
            ),
        ),
        None if !run.done() || ended.is_some_and(|e| now - e < PENDING_SECS) => (
            "pending",
            "pending: the next 10-minute import can still bring this run's jobs".to_string(),
        ),
        None => (
            "unavailable",
            "unavailable: no job record (older than collection)".to_string(),
        ),
    };
    let end_to_end = span(created, last);
    let before_first_job = span(created, first);
    let sha = format!("tested {}", short_sha(&run.sha));
    let header = [
        format!("end to end {}", took_text(end_to_end)),
        format!("before first job {}", took_text(before_first_job)),
        format!("runner time {}", took_text(Some(runner_time))),
        format!("class {class}"),
        format!("cost {cost_line}"),
        sha,
        coverage.to_string(),
    ]
    .join(" | ");
    let title = format!(
        "#{} {}  {}  {}",
        run.id,
        run.workflow,
        run.state,
        took_text(end_to_end.or(run.took))
    );
    RunDetail {
        key: run.key(),
        workflow: run.workflow.clone(),
        state: run.state.clone(),
        url: run.url.clone(),
        end_to_end,
        before_first_job,
        runner_time,
        class,
        billed_min,
        cost_usd,
        unpriced_min,
        cost_text: Shown::note(&cost_line),
        coverage_state: coverage.into(),
        coverage_text: Shown::note(&coverage_text),
        jobs: rows,
        attempts,
        title: Shown::name(&title),
        header: Shown::sub(&header),
        page: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_the_mock_does() {
        let t = |s| took_text(Some(s));
        assert_eq!(
            [t(12), t(84), t(1260), t(2590), t(6120)],
            ["12s", "1m24", "21m", "43m10", "1h42"]
        );
        assert_eq!(took_text(None), "-");
    }

    #[test]
    fn a_job_cost_cell_is_its_price_its_minutes_with_no_rate_or_unknown_never_zero() {
        assert_eq!(cost_text(Some(2.0), Some(0.016)), "$0.02");
        assert_eq!(
            cost_text(Some(0.0), Some(0.0)),
            "$0.00",
            "a configured rate of 0 is a price"
        );
        assert_eq!(cost_text(Some(33.0), None), "33m no rate");
        assert_eq!(cost_text(None, None), "-", "a job with no end is unknown");
        assert_eq!(money_text(Some(1.5), 12.0), "$1.50 + 12m no rate");
        assert_eq!(money_text(None, 0.0), "-");
    }

    #[test]
    fn hosted_is_told_by_the_runner_name_never_by_a_missing_self_hosted_label() {
        // A playground Unity gate job asks for unity and unity-gate with no self-hosted.
        let job = |runner: &str, labels: &[&str]| Job {
            runner_name: Some(runner.into()),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            ..Default::default()
        };
        let unity = job_row(&job("razer-laptop-unity-pool-1", &["unity", "unity-gate"]));
        assert_eq!(
            (unity.class.as_str(), unity.runner.as_str()),
            ("pool", "razer-laptop-unity-pool-1")
        );
        let gh = job_row(&job("GitHub Actions 12", &["ubuntu-latest"]));
        assert_eq!(
            (gh.class.as_str(), gh.runner.as_str()),
            ("hosted", "github-hosted")
        );
        // A job no runner took yet is neither.
        let unrun = job_row(&job("", &["unity", "unity-gate"]));
        assert_eq!((unrun.class.as_str(), unrun.runner.as_str()), ("-", ""));
    }

    #[test]
    fn a_job_kind_comes_from_its_cap_labels_never_from_a_runner_or_host_name() {
        let job = |runner: &str, labels: &[&str]| Job {
            runner_name: Some(runner.into()),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            ..Default::default()
        };
        let kinds: Vec<String> = [
            job("x-light-1", &["self-hosted", "unity"]),
            job("x-unity-pool-1", &["self-hosted", "light"]),
            job("x-unity-pool-1-forgejo", &["forgejo"]),
            job("aws-build-1-unity-pool-2", &["self-hosted", "unity-build"]),
            job("ms-a2-unity-pool-1", &["self-hosted", "heavy", "unity"]),
            job("mac-1", &["self-hosted", "macOS", "arm64"]),
            job("x-light-1", &["self-hosted", "linux"]),
        ]
        .iter()
        .map(kind_of)
        .collect();
        assert_eq!(
            kinds,
            ["pool", "light", "forgejo", "pool", "heavy", "macOS", "runner"]
        );
    }

    #[test]
    fn the_last_line_for_a_key_wins_and_a_torn_last_line_is_skipped() {
        let one =
            r#"{"forge":"github","repo":"o/a","run_id":1,"attempt":1,"complete":false,"jobs":[]}"#;
        let again =
            r#"{"forge":"github","repo":"o/a","run_id":1,"attempt":1,"complete":true,"jobs":[]}"#;
        let text = format!("{one}\nnot json\n{again}\n{{\"forge\":\"gith");
        let (got, bad) = archive(&text, |_| true);
        assert_eq!(bad, 1, "only the line in the middle is counted");
        assert_eq!(got.len(), 1);
        assert!(got.values().next().unwrap().complete, "the last line wins");
    }

    #[test]
    fn the_jobs_table_filters_by_facet_chip_and_a_step_word() {
        use crate::table::View;
        let job = |name: &str, conclusion: &str, class: &str, steps: &str| JobRow {
            job: name.into(),
            result: conclusion.into(),
            class: class.into(),
            steps_text: Shown::note(steps),
            ..JobRow::default()
        };
        let jobs = [
            job("lint", "success", "light", "checkout 2s"),
            job("unit", "failure", "pool", "PlayMode 43m10"),
            job("e2e", "", "pool", ""),
        ];
        let names =
            |v: View| -> Vec<String> { v.summary(&jobs).0.iter().map(|j| j.job.clone()).collect() };
        assert_eq!(
            names(View::new::<JobRow>("class:pool", "", "", "")),
            ["unit", "e2e"]
        );
        assert_eq!(names(View::new::<JobRow>("", "failed", "", "")), ["unit"]);
        assert_eq!(names(View::new::<JobRow>("", "running", "", "")), ["e2e"]);
        assert_eq!(
            names(View::new::<JobRow>("result:running", "", "", "")),
            ["e2e"],
            "no conclusion is worded and found as running"
        );
        assert_eq!(
            names(View::new::<JobRow>("playmode", "", "", "")),
            ["unit"],
            "a step's name"
        );
    }
}
