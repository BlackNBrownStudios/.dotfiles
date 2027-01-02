//! The run page's six sections, in order (docs/dashboards.md, "Run page"): Summary, Changes,
//! Tests, Jobs, Artifacts and Chain. `builds::detail` fills `RunDetail::page` when a run is opened and both
//! surfaces draw that struct; a section that cannot be read says why in its `note`, never a blank
//! or a guess.
//!
//! | section | one source                                                                               |
//! |---------|------------------------------------------------------------------------------------------|
//! | Summary | the run's ledger row and its `RunDetail` header                                           |
//! | Changes | `git log <previous run's sha>..<sha>` in the repo's clone, PRs from the PR store (`release_graph::read_prs`) |
//! | Tests   | the run's junit (`junit::load`, kept on disk), a workflow the repo declares in `testWorkflows` |
//! | Jobs    | the job archive; a run it has not reached reads `gh api .../jobs` once per open (kept `LIVE_TTL_SECS`); the stages from the workflow file's `needs:` at the run's sha |
//! | Artifacts | a workflow the repo declares in `buildWorkflows`: `gh api .../artifacts` plus, with an `artifactStore`, the home store's lister; kept on disk (a running run's `LIVE_TTL_SECS`) |
//! | Chain   | the upstream run (`workflow_run`), the release graph's tag and the channels it reached    |
//!
//! Everything outside the process (git, gh, release-state) goes through the `Runner`, so a test
//! hands it canned answers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use project_map::Registry;
use serde::{Deserialize, Serialize};

use crate::artifact_store;
use crate::builds::{timed_as, Builds, Paths, Run};
use crate::display::Shown;
use crate::junit::{self, Loaded, PickRun};
use crate::links::{Kind, Link};
use crate::run_detail::{short_sha, took_text, ts, Job, Record, RunDetail};
use crate::session_actions::{argv, Runner};

/// A live job read is reused this long, so a page that repaints on every ledger line asks GitHub
/// once. Once the run is done and every job has ended, the read is kept for good. There is no
/// event for "a job moved" on this side of the API, hence a cadence.
pub const LIVE_TTL_SECS: i64 = 30;
/// `Record::source` of jobs read live, which `run_detail::build` words as coverage `live`.
pub const LIVE_SOURCE: &str = "live";
/// The commits Changes lists; the rest are counted.
// limit(size): one list's rows on the page
pub const COMMITS_MAX: usize = 30;
/// The failed tests Tests lists; the rest are counted.
// limit(size): one list's rows on the page
pub const FAILED_MAX: usize = 25;
/// The most of a failure's text the page keeps per test.
const MESSAGE_CHARS: usize = 240;

/// What opening a run may read besides its own row.
pub struct Env<'a> {
    pub builds: &'a Builds,
    pub paths: &'a Paths,
    /// The hub cache: junit artifacts, live jobs and finished logs live under it.
    pub cache: &'a Path,
    pub runner: &'a dyn Runner,
    pub registry: Option<&'a Registry>,
    pub now: i64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub subject: Shown,
    /// The PR the PR store says merged it.
    pub pr: Option<u64>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct ChangePr {
    pub number: u64,
    pub title: Shown,
    pub url: String,
}

/// What changed since the previous run of the same workflow on the same branch.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Changes {
    /// Why there is nothing to list (`no clone of ...`, `first run ...`); empty when there is.
    pub note: Shown,
    /// `#42871 (a1b2c3d, green)`: the run the range starts at.
    pub since: String,
    pub commits: Vec<Commit>,
    /// Commits past `COMMITS_MAX`.
    pub more: usize,
    pub prs: Vec<ChangePr>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct FailedTest {
    pub tier: String,
    pub suite: String,
    #[serde(rename = "name")]
    pub test: String,
    pub message: Shown,
    /// Failed here and not in the last green run on main.
    pub new: bool,
    pub quarantined: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct TestsPart {
    /// Why there is no result (`no declared tests: ...`); empty when there is one.
    pub note: Shown,
    /// `2915 tests in 98 suites: 3 failed, ...`, or `All green: ...` when `folded`.
    pub says: Shown,
    /// Nothing failed: the section is this one line.
    pub folded: bool,
    pub totals: Option<junit::Totals>,
    pub failed: Vec<FailedTest>,
    /// Failures past `FAILED_MAX`.
    pub more: usize,
    /// What the comparison with main's last green run was: `new against #4412 (3 new)`, or why it was not made.
    pub compared: Shown,
    /// Reports that could not be read.
    pub errors: Vec<Shown>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct StageJob {
    pub id: u64,
    #[serde(rename = "name")]
    pub job: String,
    /// `green`, `red`, `running`, `queued`, `open` (not ended, status not given) or `other`.
    pub state: String,
    pub took_text: Shown,
    /// The first step that failed.
    #[serde(rename = "failing")]
    pub step: String,
    /// The job has ended, so its log opens (`/api/builds/joblog`).
    pub log: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Stage {
    pub label: Shown,
    pub jobs: Vec<StageJob>,
}

/// The run's jobs as a staged graph: a column per depth of `needs:`, left to right.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Stages {
    /// `archive`, `live` or `none`.
    pub source: String,
    /// Why the graph is one column or empty; empty when the stages are the file's.
    pub note: Shown,
    pub columns: Vec<Stage>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Hop {
    pub text: Shown,
    pub href: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Chain {
    /// `pull_request`, `workflow_run`, `schedule`: what started it.
    #[serde(rename = "trigger")]
    pub event: String,
    pub upstream: Option<Hop>,
    pub release: Option<Hop>,
    /// The channels the release reached: `steam-beta 11-19 14:02`.
    pub reached: Vec<Shown>,
    /// Where a part could not be read.
    pub notes: Vec<Shown>,
    /// Its place on Releases > Timeline.
    pub flow: Hop,
}

impl Chain {
    /// A part that could not be read, said as a note.
    fn note(&mut self, why: &str) {
        self.notes.push(Shown::note(why));
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Artifact {
    #[serde(rename = "name")]
    pub artifact: String,
    pub size: u64,
    /// `12M`, from `size`.
    #[serde(default, deserialize_with = "crate::display::read::note")]
    pub size_text: Shown,
    /// When it is dropped, RFC 3339; empty when the source did not say.
    pub expires: String,
    /// Past its retention: GitHub says so, or `expires` has gone by.
    pub expired: bool,
    /// `github` or `store` (the home artifact store).
    #[serde(rename = "place")]
    pub source: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Artifacts {
    /// Why there is nothing to list (`no declared builds: ...`); empty when there is a list.
    pub note: Shown,
    /// `6 artifacts, 640M live`; empty with no artifact.
    pub says: Shown,
    /// Live ones first, then expired, each by name.
    pub items: Vec<Artifact>,
    /// A source that could not be read (`GitHub: ...`, `store: ...`).
    pub errors: Vec<Shown>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub changes: Changes,
    pub tests: TestsPart,
    pub stages: Stages,
    pub artifacts: Artifacts,
    pub chain: Chain,
}

fn clone_of(o: &Env, run: &Run) -> Result<std::path::PathBuf, String> {
    artifact_store::clone_of(o.registry.ok_or("no project map")?, &run.repo)
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct WfJob {
    pub id: String,
    /// Its `name:`, a template a run's job name is matched against.
    pub job: Option<String>,
    /// The ids of the jobs it waits on.
    pub deps: Vec<String>,
}

/// What the page reads of a workflow file: its jobs with their `needs:`, and the workflows
/// whose end starts it (`on.workflow_run.workflows`).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Workflow {
    pub jobs: Vec<WfJob>,
    pub upstream: Vec<String>,
}

fn strip_comment(l: &str) -> &str {
    let mut quote = None;
    let mut prev = ' ';
    for (i, c) in l.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '#') if prev.is_whitespace() => return &l[..i],
            _ => {}
        }
        prev = c;
    }
    l
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(i) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return i.to_string();
        }
    }
    s.to_string()
}

/// `a, "b, c", d` as three items; the commas inside a quote stay.
fn split_list(s: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut cur, mut quote) = (String::new(), None);
    for c in s.chars() {
        match (quote, c) {
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (Some(q), c) if c == q => {
                quote = None;
                cur.push(c);
            }
            (None, ',') => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.iter()
        .map(|x| unquote(x))
        .filter(|x| !x.is_empty())
        .collect()
}

/// The items a key at `lines[i]` holds: an inline value (`k: a`, `k: [a, b]`) or the `- x` lines
/// under it, indented or level with the key (YAML allows both). Returns them and the index of the last line read.
fn items(lines: &[(usize, &str)], i: usize) -> (Vec<String>, usize) {
    let (n, l) = lines[i];
    let val = l.split_once(':').map_or("", |(_, v)| v.trim());
    if !val.is_empty() {
        let inner = val
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .unwrap_or(val);
        return (split_list(inner), i);
    }
    let mut out = vec![];
    let mut j = i;
    while j + 1 < lines.len() && lines[j + 1].0 >= n && lines[j + 1].1.starts_with('-') {
        j += 1;
        out.push(unquote(lines[j].1.trim_start_matches('-').trim()));
    }
    (out, j)
}

/// A workflow file's jobs, `needs:` and `workflow_run` triggers, by a line scanner: the files
/// are regular enough that a YAML parser would only add a dependency.
pub fn parse_workflow(text: &str) -> Workflow {
    let lines: Vec<(usize, &str)> = text
        .lines()
        .map(strip_comment)
        .filter(|l| !l.trim().is_empty())
        .map(|l| (l.len() - l.trim_start().len(), l.trim()))
        .collect();
    let mut w = Workflow::default();
    let jobs_at = lines.iter().position(|(n, l)| *n == 0 && *l == "jobs:");
    let head = &lines[..jobs_at.unwrap_or(lines.len())];
    if let Some(i) = head.iter().position(|(_, l)| *l == "workflow_run:") {
        let n = head[i].0;
        let mut j = i + 1;
        while j < head.len() && head[j].0 > n {
            if head[j].1.starts_with("workflows:") {
                w.upstream = items(head, j).0;
                break;
            }
            j += 1;
        }
    }
    let Some(ji) = jobs_at else { return w };
    let Some(&(job_indent, _)) = lines.get(ji + 1) else {
        return w;
    };
    let mut child: Option<usize> = None;
    let mut i = ji + 1;
    while i < lines.len() && lines[i].0 > 0 {
        let (n, l) = lines[i];
        if n == job_indent {
            if let Some(id) = l.strip_suffix(':') {
                w.jobs.push(WfJob {
                    id: unquote(id),
                    ..Default::default()
                });
                child = None;
            }
        } else if let Some(job) = w.jobs.last_mut() {
            let c = *child.get_or_insert(n);
            if n == c {
                if let Some(v) = l.strip_prefix("name:") {
                    job.job = Some(unquote(v));
                } else if l.starts_with("needs:") {
                    let (list, last) = items(&lines, i);
                    job.deps = list;
                    i = last;
                }
            }
        }
        i += 1;
    }
    w
}

/// How well a run's job name `actual` names workflow job `j`: the length of the template it
/// matches (a matrix adds ` (value)`, a reusable workflow ` / inner`), 0 for none.
fn match_len(actual: &str, j: &WfJob) -> usize {
    let t = j.job.as_deref().unwrap_or(&j.id);
    let t = t.split("${{").next().unwrap_or(t);
    let whole = !j.job.as_deref().unwrap_or(&j.id).contains("${{");
    let t = if whole { t } else { t.trim_end() };
    if t.is_empty() {
        return 0;
    }
    let hit = actual == t
        || actual.starts_with(&format!("{t} ("))
        || actual.starts_with(&format!("{t} / "))
        || (!whole && actual.starts_with(t));
    if hit {
        t.len()
    } else {
        0
    }
}

fn state_of(j: &Job) -> &'static str {
    match j.result.as_deref() {
        Some("success") => "green",
        Some(c) if agent_core::ci::failed(c) => "red",
        Some(_) => "other",
        None => match j.status.as_deref() {
            Some("in_progress") => "running",
            Some("queued" | "waiting" | "pending") => "queued",
            _ => "open",
        },
    }
}

fn stage_job(j: &Job) -> StageJob {
    let took = crate::run_detail::span(ts(&j.started_at), ts(&j.completed_at));
    let step = j
        .steps
        .iter()
        .find(|s| s.result.as_deref().is_some_and(agent_core::ci::failed))
        .map(|s| s.step.clone())
        .unwrap_or_default();
    StageJob {
        id: j.id,
        job: j.job.clone(),
        state: state_of(j).into(),
        took_text: Shown::note(&if j.started_at.is_some() {
            took_text(took)
        } else {
            "-".into()
        }),
        step,
        log: j.result.is_some() && j.id != 0 && j.url.is_some(),
    }
}

/// The jobs drawn as columns by their depth in the file's `needs:` graph. With no file, or none of
/// its jobs matching, one column says why instead of inventing an order.
pub fn stages(jobs: &[Job], wf: Result<&Workflow, &str>, source: &str) -> Stages {
    let flat = |note: String| Stages {
        source: source.into(),
        note: Shown::note(&note),
        columns: if jobs.is_empty() {
            vec![]
        } else {
            vec![Stage {
                label: Shown::sub("Jobs"),
                jobs: ordered(jobs.iter().collect()),
            }]
        },
    };
    if jobs.is_empty() {
        return Stages {
            source: source.into(),
            ..Default::default()
        };
    }
    let wf = match wf {
        Ok(w) if !w.jobs.is_empty() => w,
        Ok(_) => return flat("the workflow file lists no jobs: stages unknown".into()),
        Err(e) => return flat(format!("{e}: stages unknown")),
    };
    let mut depth: HashMap<&str, usize> = wf.jobs.iter().map(|j| (j.id.as_str(), 0)).collect();
    for _ in 0..wf.jobs.len() {
        for j in &wf.jobs {
            let d = j
                .deps
                .iter()
                .filter_map(|n| depth.get(n.as_str()))
                .max()
                .map_or(0, |m| m + 1);
            depth.insert(j.id.as_str(), d.min(wf.jobs.len()));
        }
    }
    let mut by: std::collections::BTreeMap<Option<usize>, Vec<&Job>> = Default::default();
    for j in jobs {
        let best = wf
            .jobs
            .iter()
            .map(|w| (match_len(&j.job, w), w))
            .filter(|(n, _)| *n > 0)
            .max_by_key(|(n, _)| *n);
        by.entry(best.map(|(_, w)| depth[w.id.as_str()]))
            .or_default()
            .push(j);
    }
    if by.keys().all(Option::is_none) {
        return flat("no job of this run matches the workflow file: stages unknown".into());
    }
    let mut columns = vec![];
    let mut n = 0;
    // `None` sorts first in a BTreeMap, so the unplaced come last by pulling them out.
    let other = by.remove(&None);
    for (_, js) in by {
        n += 1;
        columns.push(Stage {
            label: Shown::sub(&format!("Stage {n}")),
            jobs: ordered(js),
        });
    }
    if let Some(js) = other {
        columns.push(Stage {
            label: Shown::sub("Not in the file"),
            jobs: ordered(js),
        });
    }
    Stages {
        source: source.into(),
        note: Shown::default(),
        columns,
    }
}

/// A run's jobs as boxes in start order, each with its state, time and first failing step: what
/// a release page draws inside one run's box (`release_page`).
pub(crate) fn job_boxes(jobs: &[Job]) -> Vec<StageJob> {
    ordered(jobs.iter().collect())
}

fn ordered(mut js: Vec<&Job>) -> Vec<StageJob> {
    js.sort_by_key(|j| (ts(&j.started_at).unwrap_or(i64::MAX), j.job.clone()));
    js.into_iter().map(stage_job).collect()
}

#[derive(Deserialize)]
struct JobList {
    jobs: Vec<Job>,
}

fn iso(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// The jobs of a GitHub run's attempt from `gh api`, kept under the cache `LIVE_TTL_SECS` (for
/// good once the run is done and every job ended): one call per open of a run the archive has not
/// reached, however often the page repaints.
pub fn live_record(o: &Env, run: &Run) -> Result<Record, String> {
    if run.forge != "github" {
        return Err("only GitHub runs read live".into());
    }
    if !junit::safe_repo(&run.repo) {
        return Err(format!("not a repository name: {}", run.repo));
    }
    let file = o.cache.join("live-jobs").join(format!(
        "{}-{}-{}.json",
        run.repo.replace('/', "_"),
        run.id,
        run.attempt
    ));
    let record = |at: i64, body: &str| -> Result<Record, String> {
        let mut jobs = vec![];
        for page in serde_json::Deserializer::from_str(body).into_iter::<JobList>() {
            jobs.extend(page.map_err(|e| format!("job list: {e}"))?.jobs);
        }
        Ok(Record {
            forge: run.forge.clone(),
            repo: run.repo.clone(),
            run_id: run.id,
            attempt: run.attempt,
            source: LIVE_SOURCE.into(),
            complete: false,
            fetched_at: iso(at),
            jobs,
        })
    };
    if let Ok(text) = std::fs::read_to_string(&file) {
        let mut it = text.splitn(2, '\n');
        let head: Vec<&str> = it.next().unwrap_or_default().split(' ').collect();
        if let (Some(at), Some(fin), Some(body)) = (
            head.first().and_then(|a| a.parse::<i64>().ok()),
            head.get(1),
            it.next(),
        ) {
            if *fin == "final" || o.now - at < LIVE_TTL_SECS {
                return record(at, body);
            }
        }
    }
    // 30 a page, schedules-sync's JOBS_PAGE: GitHub 502s a 65-job attempt at 100.
    let url = format!(
        "repos/{}/actions/runs/{}/attempts/{}/jobs?per_page=30",
        run.repo, run.id, run.attempt
    );
    let body = o.runner.run(&argv(&["gh", "api", "--paginate", &url]))?;
    let rec = record(o.now, &body)?;
    let fin = run.done() && !rec.jobs.is_empty() && rec.jobs.iter().all(|j| j.result.is_some());
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // lossy: a cache; the next read asks GitHub again (stderr is the TUI's screen).
    let _ = std::fs::write(
        &file,
        format!("{} {}\n{body}", o.now, if fin { "final" } else { "open" }),
    );
    Ok(rec)
}

/// The jobs the page names: the archive record when it has one, else the live read.
pub fn record_of(o: &Env, run: &Run, rec: Option<&Record>) -> Result<Record, String> {
    rec.cloned().map(Ok).unwrap_or_else(|| live_record(o, run))
}

/// A job of the run, so a log is only ever fetched for a job that belongs to it.
pub fn job_in(held: Record, run: &Run, id: u64) -> Result<Job, String> {
    held.jobs
        .into_iter()
        .find(|j| j.id == id)
        .ok_or_else(|| format!("job {id} is not a job of run {}", run.id))
}

fn prev_run<'a>(b: &'a Builds, run: &Run) -> Option<&'a Run> {
    let me = timed_as(&run.workflow, &run.path);
    b.rows
        .iter()
        .filter(|r| {
            r.repo == run.repo
                && r.branch == run.branch
                && r.id != run.id
                && r.done()
                && r.started < run.started
                && timed_as(&r.workflow, &r.path) == me
        })
        .max_by_key(|r| (r.started, r.attempt))
}

fn changes(o: &Env, run: &Run) -> Changes {
    let none = |note: String| Changes {
        note: Shown::note(&note),
        ..Default::default()
    };
    let Some(prev) = prev_run(o.builds, run) else {
        return none(format!(
            "no earlier run of {} on {} in the ledger's 30 days",
            timed_as(&run.workflow, &run.path),
            if run.branch.is_empty() {
                "this branch"
            } else {
                &run.branch
            }
        ));
    };
    let since = format!("#{} ({}, {})", prev.id, short_sha(&prev.sha), prev.state);
    if prev.sha == run.sha {
        return none(format!(
            "same commit as #{}: a re-run, nothing changed",
            prev.id
        ));
    }
    if !agent_core::forge::is_sha(&prev.sha) || !agent_core::forge::is_sha(&run.sha) {
        return none("a run's sha is not a commit id".into());
    }
    let dir = match clone_of(o, run) {
        Ok(d) => d,
        Err(e) => return none(e),
    };
    let range = format!("{}..{}", prev.sha, run.sha);
    let out = o.runner.run(&argv(&[
        "git",
        "-C",
        &dir.to_string_lossy(),
        "log",
        "--format=%H%x09%s",
        &range,
    ]));
    let out = match out {
        Ok(t) => t,
        Err(e) => {
            return none(format!(
                "git log {range} failed in the clone ({e}); fetch {} there",
                run.repo
            ))
        }
    };
    let mut commits: Vec<(String, String)> = out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(h, s)| (h.to_string(), s.to_string()))
        .collect();
    if commits.is_empty() {
        return none(format!(
            "no commits between {range}: the history was rewritten"
        ));
    }
    let more = commits.len().saturating_sub(COMMITS_MAX);
    commits.truncate(COMMITS_MAX);
    let (store, _) = crate::release_graph::read_prs(&o.paths.prs);
    let repo = crate::release_graph::repo_key(&run.repo);
    let mine = |p: &&crate::release_graph::Pr| crate::release_graph::repo_key(&p.repo) == repo;
    let merged_by = |sha: &str| {
        store
            .iter()
            .filter(mine)
            .find(|p| p.merge_sha.as_deref() == Some(sha))
            .map(|p| p.number)
    };
    let commits: Vec<Commit> = commits
        .into_iter()
        .map(|(h, subject)| Commit {
            pr: merged_by(&h),
            sha: short_sha(&h).to_string(),
            subject: Shown::name(&subject),
        })
        .collect();
    let mut numbers: Vec<u64> = run.prs.clone();
    for c in &commits {
        if let Some(n) = c.pr.filter(|n| !numbers.contains(n)) {
            numbers.push(n);
        }
    }
    let prs = numbers
        .into_iter()
        .map(|n| {
            let p = store.iter().filter(mine).find(|p| p.number == n);
            ChangePr {
                number: n,
                title: Shown::name(p.map_or("", |p| p.title.full())),
                url: p.map(|p| p.url.clone()).unwrap_or_default(),
            }
        })
        .collect();
    Changes {
        note: Shown::default(),
        since,
        commits,
        more,
        prs,
    }
}

fn pick(reg: &Registry, r: &Run) -> PickRun {
    PickRun {
        sha: short_sha(&r.sha).to_string(),
        rank: reg
            .test_workflows(&r.repo)
            .iter()
            .position(|w| *w == r.path)
            .unwrap_or(0),
        artifacts: reg.test_artifacts(&r.repo),
        store: artifact_store::lister(reg, &r.repo),
        ..PickRun::of(r)
    }
}

/// The run's results with the failures `repo`'s quarantine holds marked quarantined.
pub fn applied(b: &Builds, repo: &str, l: &Loaded) -> Loaded {
    let lane = b
        .quarantine
        .iter()
        .find(|l| l.repo.eq_ignore_ascii_case(repo));
    l.quarantined(&lane.map(crate::quarantine::Lane::held).unwrap_or_default())
}

fn identity(tier: &str, suite: &str, c: &junit::Case) -> String {
    let name = if c.fullname.is_empty() {
        &c.test
    } else {
        &c.fullname
    };
    format!("{tier}/{suite}/{name}")
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or_default().trim();
    l.chars().take(MESSAGE_CHARS).collect()
}

fn declared_workflow<'a>(
    o: &Env<'a>,
    run: &Run,
    kind: &str,
    field: &str,
    workflows: impl FnOnce(&Registry, &str) -> Vec<String>,
) -> Result<&'a Registry, String> {
    let reg = o
        .registry
        .ok_or_else(|| format!("no declared {kind}: there is no project map to say"))?;
    if run.forge != "github" || !workflows(reg, &run.repo).contains(&run.path) {
        return Err(format!(
            "no declared {kind}: {} is not in {field} for {}",
            timed_as(&run.workflow, &run.path),
            run.repo
        ));
    }
    Ok(reg)
}

fn tests(o: &Env, run: &Run) -> TestsPart {
    let note = |n: String| TestsPart {
        note: Shown::note(&n),
        ..Default::default()
    };
    let reg = match declared_workflow(o, run, "tests", "testWorkflows", Registry::test_workflows) {
        Ok(reg) => reg,
        Err(e) => return note(e),
    };
    if !run.done() {
        return note("the results arrive when the run ends".into());
    }
    if run.state == "other" {
        return note("cancelled or skipped: it uploaded no results".into());
    }
    let loaded = match junit::load(o.cache, &pick(reg, run), o.runner) {
        Ok(l) => l,
        Err(e) => return note(format!("results not read: {e}")),
    };
    if loaded.suites.is_empty() {
        return TestsPart {
            note: Shown::note(
                loaded
                    .note
                    .as_ref()
                    .map_or("the run's reports hold no tests", |n| n.full()),
            ),
            errors: loaded.errors.clone(),
            ..Default::default()
        };
    }
    let l = applied(o.builds, &run.repo, &loaded);
    let totals = junit::totals(&l.suites);
    if totals.failed == 0 && totals.quarantined == 0 {
        return TestsPart {
            says: Shown::note(&format!("All green: {}", totals.says())),
            folded: true,
            totals: Some(totals),
            errors: l.errors.clone(),
            ..Default::default()
        };
    }
    test_failures(o, run, reg, &l, totals)
}

fn test_failures(
    o: &Env,
    run: &Run,
    reg: &Registry,
    l: &Loaded,
    totals: junit::Totals,
) -> TestsPart {
    let (mut compared, before) = test_comparison(o, run, reg, totals.failed);
    let mut failed = failed_tests(l, before.as_ref());
    // Failed first, the new ones before the old, the quarantined last.
    failed.sort_by_key(|f| (f.quarantined, !f.new));
    let new = failed.iter().filter(|f| f.new).count();
    if before.is_some() {
        compared = format!("{compared} ({new} new)");
    }
    let more = failed.len().saturating_sub(FAILED_MAX);
    failed.truncate(FAILED_MAX);
    TestsPart {
        says: Shown::note(&totals.says()),
        totals: Some(totals),
        failed,
        more,
        compared: Shown::note(&compared),
        errors: l.errors.clone(),
        ..Default::default()
    }
}

fn test_comparison(
    o: &Env,
    run: &Run,
    reg: &Registry,
    failed: usize,
) -> (String, Option<HashSet<String>>) {
    let mut compared = String::new();
    let mut before: Option<HashSet<String>> = None;
    if failed > 0 {
        let base = o
            .builds
            .rows
            .iter()
            .filter(|r| {
                r.repo == run.repo
                    && r.path == run.path
                    && r.id != run.id
                    && matches!(r.branch.as_str(), "main" | "master")
                    && r.state == "green"
                    && r.started < run.started
            })
            .max_by_key(|r| r.started);
        match base {
            None => {
                compared = "new failures not marked: no earlier green run on main to compare".into()
            }
            Some(b) => match junit::load(o.cache, &pick(reg, b), o.runner) {
                Err(e) => compared = format!("new failures not marked: #{} not read ({e})", b.id),
                Ok(bl) if bl.suites.is_empty() => {
                    compared = format!("new failures not marked: #{} has no results", b.id)
                }
                Ok(bl) => {
                    let bl = applied(o.builds, &b.repo, &bl);
                    before = Some(
                        bl.suites
                            .iter()
                            .flat_map(|s| {
                                s.cases
                                    .iter()
                                    .filter(|c| c.result == "failed")
                                    .map(|c| identity(&s.tier, &s.suite, c))
                            })
                            .collect(),
                    );
                    compared = format!("against #{} on {}", b.id, b.branch);
                }
            },
        }
    }
    (compared, before)
}

fn failed_tests(l: &Loaded, before: Option<&HashSet<String>>) -> Vec<FailedTest> {
    let mut failed: Vec<FailedTest> = vec![];
    for s in &l.suites {
        for c in s
            .cases
            .iter()
            .filter(|c| matches!(c.result.as_str(), "failed" | "quarantined"))
        {
            failed.push(FailedTest {
                tier: s.tier.clone(),
                suite: s.suite.clone(),
                test: c.test.clone(),
                message: Shown::note(&first_line(&c.failure_log)),
                new: c.result == "failed"
                    && before.is_some_and(|b| !b.contains(&identity(&s.tier, &s.suite, c))),
                quarantined: c.result == "quarantined",
            });
        }
    }
    failed
}

/// Where a run's artifact list is kept: `<epoch> final|open` on the first line, the JSON after it.
fn artifact_file(o: &Env, run: &Run) -> std::path::PathBuf {
    o.cache.join("artifacts").join(format!(
        "{}-{}-{}.json",
        run.repo.replace('/', "_"),
        run.id,
        run.attempt
    ))
}

#[derive(Deserialize)]
struct GhArtifact {
    name: String,
    #[serde(default)]
    size_in_bytes: u64,
    #[serde(default)]
    expired: bool,
    #[serde(default)]
    expires_at: Option<String>,
}

#[derive(Deserialize)]
struct GhArtifacts {
    #[serde(default)]
    artifacts: Vec<GhArtifact>,
}

fn github_artifacts(o: &Env, run: &Run) -> Result<Vec<Artifact>, String> {
    let url = format!(
        "repos/{}/actions/runs/{}/artifacts?per_page=100",
        run.repo, run.id
    );
    let body = o.runner.run(&argv(&["gh", "api", "--paginate", &url]))?;
    let mut out = vec![];
    for page in serde_json::Deserializer::from_str(&body).into_iter::<GhArtifacts>() {
        let page = page.map_err(|e| format!("artifact list: {e}"))?;
        out.extend(page.artifacts.into_iter().map(|a| Artifact {
            artifact: a.name,
            size: a.size_in_bytes,
            expires: a.expires_at.unwrap_or_default(),
            expired: a.expired,
            source: "github".into(),
            ..Default::default()
        }));
    }
    Ok(out)
}

/// The run's artifacts in the home store, from the repo's declared lister (`artifact_store`).
fn store_artifacts(
    o: &Env,
    run: &Run,
    script: Result<PathBuf, String>,
) -> Result<Vec<Artifact>, String> {
    let listed = artifact_store::ls(o.runner, &run.repo, &script?, "", run.id)?;
    Ok(listed
        .into_iter()
        .map(|l| Artifact {
            artifact: l.artifact,
            size: l.size,
            expires: l.expires,
            source: "store".into(),
            ..Default::default()
        })
        .collect())
}

/// What the run built: its artifacts on GitHub and, for a repo with an `artifactStore`, in the home
/// store. Read once on open and kept for good when the run is done (a finished run's artifacts do
/// not change; whether one has expired is judged against the clock at each read), a running run's
/// for `LIVE_TTL_SECS`. A source that fails is named and not kept, so the next open asks again.
fn artifacts(o: &Env, run: &Run) -> Artifacts {
    let note = |n: String| Artifacts {
        note: Shown::note(&n),
        ..Default::default()
    };
    let reg = match declared_workflow(
        o,
        run,
        "builds",
        "buildWorkflows",
        Registry::build_workflows,
    ) {
        Ok(reg) => reg,
        Err(e) => return note(e),
    };
    if !junit::safe_repo(&run.repo) {
        return note(format!("not a repository name: {}", run.repo));
    }
    let (mut items, errors) = artifact_items(o, run, reg);
    for a in &mut items {
        let past = chrono::DateTime::parse_from_rfc3339(&a.expires)
            .map(|t| t.timestamp() <= o.now)
            .unwrap_or(false);
        a.expired = a.expired || past;
        a.size_text = Shown::note(&crate::host_now::bytes(a.size as f64));
    }
    items.sort_by(|a, b| (a.expired, &a.artifact).cmp(&(b.expired, &b.artifact)));
    let live: Vec<&Artifact> = items.iter().filter(|a| !a.expired).collect();
    let says = if items.is_empty() {
        String::new()
    } else if live.is_empty() {
        format!("{} artifacts, all expired", items.len())
    } else {
        format!(
            "{} artifacts, {} live",
            items.len(),
            crate::host_now::bytes(live.iter().map(|a| a.size).sum::<u64>() as f64)
        )
    };
    let note = if items.is_empty() && errors.is_empty() {
        if run.done() {
            "the run uploaded no artifact, or its retention has dropped them".to_string()
        } else {
            "no artifact yet: they arrive as the jobs end".to_string()
        }
    } else {
        String::new()
    };
    Artifacts {
        note: Shown::note(&note),
        says: Shown::note(&says),
        items,
        errors: crate::display::Shown::notes(errors),
    }
}

fn artifact_items(o: &Env, run: &Run, reg: &Registry) -> (Vec<Artifact>, Vec<String>) {
    let file = artifact_file(o, run);
    let mut items: Vec<Artifact> = vec![];
    let mut errors: Vec<String> = vec![];
    let kept = std::fs::read_to_string(&file).ok().and_then(|text| {
        let (head, body) = text.split_once('\n')?;
        let (at, fin) = head.split_once(' ')?;
        let fresh = fin == "final" || o.now - at.parse::<i64>().ok()? < LIVE_TTL_SECS;
        fresh
            .then(|| serde_json::from_str::<Vec<Artifact>>(body).ok())
            .flatten()
    });
    match kept {
        Some(k) => items = k,
        None => {
            match github_artifacts(o, run) {
                Ok(a) => items.extend(a),
                Err(e) => errors.push(format!("GitHub: {e}")),
            }
            if let Some(script) = artifact_store::lister(reg, &run.repo) {
                match store_artifacts(o, run, script) {
                    Ok(a) => items.extend(a),
                    Err(e) => errors.push(format!("store: {e}")),
                }
            }
            if errors.is_empty() {
                if let (Some(dir), Ok(body)) = (file.parent(), serde_json::to_string(&items)) {
                    let _ = std::fs::create_dir_all(dir);
                    // lossy: a cache, as above.
                    let _ = std::fs::write(
                        &file,
                        format!(
                            "{} {}\n{body}",
                            o.now,
                            if run.done() && !items.is_empty() {
                                "final"
                            } else {
                                "open"
                            }
                        ),
                    );
                }
            }
        }
    }
    (items, errors)
}

fn run_hop(r: &Run) -> Hop {
    Hop {
        text: Shown::name(&format!("#{} {} {}", r.id, r.workflow, r.state)),
        href: Link::to(Kind::CiRun, format!("{}/{}", r.project(), r.id)).href(),
    }
}

fn chain(o: &Env, run: &Run, wf: Result<&Workflow, &str>) -> Chain {
    let mut c = Chain {
        event: run.event.clone(),
        flow: Hop {
            text: Shown::name(&format!("Flow: {}", run.project())),
            href: Link::tab("releases/flow").href(),
        },
        ..Default::default()
    };
    upstream_chain(o, run, wf, &mut c);
    let Some(rel) = &run.release else {
        return c;
    };
    c.release = Some(Hop {
        text: Shown::name(&format!("{} {}", rel.project, rel.tag)),
        href: crate::release_page::link(&rel.project, &rel.tag).href(),
    });
    release_channels(o, &rel.project, &rel.tag, &mut c);
    c
}

fn upstream_chain(o: &Env, run: &Run, wf: Result<&Workflow, &str>, c: &mut Chain) {
    if run.event == "workflow_run" {
        match wf {
            Ok(w) if !w.upstream.is_empty() => {
                let up = o
                    .builds
                    .rows
                    .iter()
                    .filter(|r| {
                        r.repo == run.repo
                            && r.sha == run.sha
                            && r.id != run.id
                            && r.started <= run.started
                            && w.upstream.contains(&r.workflow)
                    })
                    .max_by_key(|r| r.started);
                match up {
                    Some(r) => c.upstream = Some(run_hop(r)),
                    None => c.note(&format!(
                        "upstream: no run of {} on {} in the ledger",
                        w.upstream.join(" or "),
                        short_sha(&run.sha)
                    )),
                }
            }
            Ok(_) => c.note("upstream: the workflow file names no workflow_run trigger"),
            Err(e) => c.note(&format!("upstream not read: {e}")),
        }
    }
}

fn release_channels(o: &Env, project: &str, tag: &str, c: &mut Chain) {
    match crate::releases::snapshot(o.runner) {
        Err(e) => c.note(&format!("channels not read: {e}")),
        Ok(s) => {
            let channels: Vec<_> = s
                .rows
                .iter()
                .filter(|r| r.project == project)
                .cloned()
                .collect();
            let line = s.releases.get(project);
            match line.and_then(|l| l.tags.iter().find(|t| t.tag == tag).map(|t| (l, t))) {
                None => c.note(&format!(
                    "channels: {} is not in {}'s tag history",
                    tag, project
                )),
                Some((l, t)) => {
                    c.reached = crate::release_graph::reached(t, &l.tags, &channels)
                        .into_iter()
                        .map(|x| {
                            let when =
                                x.at.map(|a| format!(" {}", crate::pipeline::dated(a)))
                                    .unwrap_or_default();
                            let how = match x.kind.as_str() {
                                "pin" => " (pin)",
                                "live" => " (live)",
                                _ => "",
                            };
                            Shown::note_kept(&format!("{}{when}{how}", x.id))
                        })
                        .collect();
                    if c.reached.is_empty() {
                        c.note("channels: none reached yet");
                    }
                }
            }
        }
    }
}

/// The file of the workflow a run ran, at its sha, from the repo's clone.
fn workflow_text(o: &Env, run: &Run) -> Result<String, String> {
    if run.path.is_empty() || run.path.starts_with('-') || run.path.contains("..") {
        return Err("the run names no workflow file".into());
    }
    if !agent_core::forge::is_sha(&run.sha) {
        return Err("the run's sha is not a commit id".into());
    }
    let dir = clone_of(o, run)?;
    // A Forgejo task names its workflow by file name alone; Forgejo reads `.forgejo/workflows`, else
    // `.github/workflows`, so those are where the file is looked for.
    let at = if run.forge == "forgejo" && !run.path.contains('/') {
        vec![
            format!(".forgejo/workflows/{}", run.path),
            format!(".github/workflows/{}", run.path),
        ]
    } else {
        vec![run.path.clone()]
    };
    let mut err = String::new();
    for p in &at {
        match o.runner.run(&argv(&[
            "git",
            "-C",
            &dir.to_string_lossy(),
            "show",
            &format!("{}:{p}", run.sha),
        ])) {
            Ok(text) => return Ok(text),
            Err(e) => err = e,
        }
    }
    Err(format!(
        "{} at {} is not in the clone ({err})",
        run.path,
        short_sha(&run.sha)
    ))
}

/// The sections of `run`, opened. `rec` is the record its jobs came from (the archive's or a
/// live read); `live_error` says why a live read that was due failed.
pub fn page(
    o: &Env,
    run: &Run,
    rec: Option<&Record>,
    live_error: Option<&str>,
    d: &RunDetail,
) -> Page {
    let text = workflow_text(o, run);
    let wf = text.as_deref().map(parse_workflow);
    let wf_ref: Result<&Workflow, &str> = wf.as_ref().map_err(|e| e.as_str());
    let mut st = match rec {
        Some(r) => stages(
            &r.jobs,
            wf_ref,
            if r.source == LIVE_SOURCE {
                "live"
            } else {
                "archive"
            },
        ),
        None => Stages {
            source: "none".into(),
            ..Default::default()
        },
    };
    if rec.is_none() {
        st.note = Shown::note(&match live_error {
            Some(e) => format!("jobs not read: {e}"),
            None => d.coverage_text.full().to_string(),
        });
    }
    Page {
        changes: changes(o, run),
        tests: tests(o, run),
        stages: st,
        artifacts: artifacts(o, run),
        chain: chain(o, run, wf_ref),
    }
}

#[cfg(test)]
mod tests_mod;
