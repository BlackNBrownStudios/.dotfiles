//! Infra's Pipelines view: one row per workflow of each repo, on or off, when it is scheduled,
//! when it next runs, how its last run went and how it usually goes. A repo `schedules-sync`
//! reads lists every workflow file on its base, run or not; a repo it does not read (Forgejo)
//! lists the workflows the builds ledger has runs of.
//!
//! | fact                       | home                                                              |
//! |----------------------------|-------------------------------------------------------------------|
//! | which pipelines            | state.json (`schedules-sync`): the base's files, scheduled (`workflows`) and not (`unscheduled`); else the ledger's `(repo, path)` |
//! | its crons, purpose, jobs   | state.json `workflows[]`                                          |
//! | on or held from the night  | state.json `night`: the repo's `config/ci/nightly.json`, by file name |
//! | what starts the night      | the registry: `trackers.<repo>.nightRunner`; its schedule, next and last start from its conf and timer (`schedules::runner_starts`) |
//! | its runs                   | the builds ledger by the workflow's file; a night member's by its nightly title (`builds::timed_as`), so a PR's affected run of the same file is not the nightly |
//! | pass, runs, usual, p90     | `builds::time_of` over those runs, the ledger's window (`builds::KEEP_DAYS`) |
//!
//! How a row's state is decided is on [`one`].

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::builds::{self, Run};
use crate::display::{Notes, Shown};
use crate::links::{Kind, Link};
use crate::schedules::{self, CiRepo, CiState, CiWorkflow, Starts};
use crate::session_actions::Runner;
use crate::table::{Row, Val};

pub mod page;

/// How long past a due start a pipeline may go without a run before it reads late: a GitHub
/// cron slot can start hours behind, and the night set runs for over an hour.
pub const LATE_SECS: i64 = 3 * 3600;
/// The runs an opened pipeline lists, newest first.
pub const DETAIL_RUNS: usize = 10;

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Pipeline {
    /// `red`, `amber`, `ok` or `off`.
    pub state: String,
    /// Why it is in that state: `last run on main failed 11-11 22:04`.
    pub why: Shown,
    pub forge: String,
    /// The repo's slug; `project` is what the column draws.
    pub repo: String,
    pub project: String,
    /// Its name: the night set's run title, the workflow's `name:`, else its file's.
    pub pipeline: Shown,
    /// The workflow's file in the repo (`.github/workflows/test.yml`); the column draws its name.
    pub file: String,
    /// What started its runs, most first (`dispatch, pr`), and `cron` when it has one: event
    /// words, the facet `trigger:cron` reads.
    #[serde(rename = "trigger")]
    pub on: String,
    /// `on` in the night step, `wide` in the step after it, `held` out of the night, empty when not a member.
    pub nightly: String,
    /// Its crons in words, or the night runner's schedule.
    pub schedule: String,
    pub next: Option<i64>,
    /// The runner that starts the night set, for a member.
    pub runner: Option<String>,
    /// When its last finished run started.
    pub last: Option<i64>,
    pub last_id: Option<u64>,
    /// The last finished run's conclusion.
    pub last_result: String,
    /// The pass rate (`agent_core::ci::verdict`) of its finished runs; none when none counted.
    pub pass: Option<u32>,
    pub runs: usize,
    pub usual: Option<i64>,
    pub p90: Option<i64>,
    pub running: usize,
    /// The Schedules row its next start is on: the runner, else `<repo> / <name>` for a cron.
    #[serde(skip)]
    next_row: String,
}

impl Pipeline {
    fn rank(&self) -> u8 {
        match self.state.as_str() {
            "red" => 0,
            "amber" => 1,
            _ => 2,
        }
    }

    fn file_name(&self) -> &str {
        self.file.rsplit('/').next().unwrap_or(&self.file)
    }
}

impl Row for Pipeline {
    const COLUMNS: &'static [&'static str] = &[
        "state", "repo", "pipeline", "file", "trigger", "nightly", "schedule", "next", "last",
        "pass", "runs", "usual", "p90", "running",
    ];
    const STATES: &'static [&'static str] = &["all", "red", "amber", "ok", "off"];
    const FACETS: &'static [&'static str] = &["repo", "trigger", "nightly"];
    const LEAD: &'static str = "pipeline";
    const GLANCE: &'static [&'static str] = &["state", "next", "pass"];
    const STATUS: &'static str = "state";
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("red", "its last run on the base failed"),
        (
            "amber",
            "late for a start, or its last base run stopped before a verdict",
        ),
        (
            "ok",
            "its last run on the base passed, or it runs only on branches",
        ),
        (
            "off",
            "held from the night, or nothing ran it in the window",
        ),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "state" => Val::dash(&self.state),
            "repo" => Val::dash(&self.project),
            "pipeline" => Val::dash(self.pipeline.full()),
            "file" => Val::dash(self.file_name()),
            "trigger" => Val::dash(&self.on),
            "nightly" => Val::dash(&self.nightly),
            "schedule" => Val::dash(&self.schedule),
            "next" => Val::int(self.next),
            "last" => Val::int(self.last),
            "pass" => self.pass.map_or(Val::None, |p| Val::Num(f64::from(p))),
            "runs" => Val::Num(self.runs as f64),
            "usual" => Val::int(self.usual),
            "p90" => Val::int(self.p90),
            "running" if self.running > 0 => Val::Num(self.running as f64),
            _ => Val::None,
        }
    }

    /// `trigger:cron` finds `dispatch, cron`.
    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "trigger" => self
                .on
                .split(", ")
                .filter(|t| !t.is_empty())
                .map(|t| Val::Text(t.to_string()))
                .collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, state: &str) -> bool {
        state == "all" || self.state == state
    }

    /// The last run opens its record, the next start its Schedules row, the repo its project.
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "last" => self
                .last_id
                .map(|id| Link::to(Kind::CiRun, format!("{}/{id}", self.project))),
            "next" if !self.next_row.is_empty() => {
                Some(Link::to(Kind::Schedule, self.next_row.clone()))
            }
            "repo" => Some(Link::to(Kind::Project, self.project.clone())),
            _ => None,
        }
    }

    fn text(&self) -> String {
        [
            &self.state,
            self.repo.as_str(),
            &self.project,
            self.pipeline.full(),
            &self.file,
            &self.on,
            &self.nightly,
            &self.schedule,
            self.why.full(),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// Every pipeline, red first, then amber, then by repo and name.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Pipelines {
    pub at: i64,
    /// `52 pipelines in 9 repos, 2 red, 4 held from the night`.
    pub summary: crate::display::Shown,
    pub red: usize,
    pub rows: Vec<Pipeline>,
    /// `<source>: <why>` for each source that could not be read.
    pub errors: Vec<crate::display::Shown>,
}

/// An opened pipeline: what it is for, what it is made of, and its last runs.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Detail {
    pub row: Pipeline,
    pub purpose: Option<Shown>,
    /// Each cron and its words: `0 9 * * 1 (09:00 Mon)`.
    pub crons: Vec<Shown>,
    /// Its jobs by layer (`schedules::layers`).
    pub jobs: Shown,
    /// The run title the night set starts it as, for a member.
    pub night_title: Option<Shown>,
    pub runs: Vec<DetailRun>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct DetailRun {
    pub id: u64,
    pub attempt: u32,
    pub started: i64,
    pub branch: String,
    pub event: String,
    pub title: crate::display::Shown,
    pub state: String,
    /// Its conclusion (`success`, `failure`); none while it runs.
    #[serde(rename = "conclusion")]
    pub result: Option<String>,
    pub took: Option<i64>,
    /// Its record (`links::Kind::CiRun`).
    pub link: Link,
}

impl DetailRun {
    /// Its conclusion, or its state while it has none.
    fn result(&self) -> &str {
        self.result.as_deref().unwrap_or(&self.state)
    }
}

/// An opened pipeline's last runs are a table (`hub_core::table`): agent-web serves them under the
/// `lr` view keys of `/api/pipelines/detail`, newest first as read.
impl Row for DetailRun {
    const COLUMNS: &'static [&'static str] =
        &["started", "result", "branch", "event", "title", "took"];
    const STATES: &'static [&'static str] = &["all", "failed", "passed"];
    const FACETS: &'static [&'static str] = &["result", "branch", "event"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["started", "result"];
    const STATUS: &'static str = "result";

    fn val(&self, col: &str) -> Val {
        match col {
            "started" => Val::Num(self.started as f64),
            "result" => Val::word(self.result()),
            "branch" => Val::word(&self.branch),
            "event" => Val::word(&self.event),
            "title" => Val::word(self.title.text()),
            "took" => Val::from(self.took.map(|t| t as f64)),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "failed" => crate::run_detail::failed(self.result()),
            "passed" => self.result() == "success",
            _ => true,
        }
    }

    fn link(&self, col: &str) -> Option<Link> {
        (col == "started").then(|| self.link.clone())
    }
}

/// What the view is built from: state.json, the night runners and their starts.
#[derive(Debug, Default, Clone)]
pub struct Sources {
    pub ci: CiState,
    /// A repo's slug to the runner that starts its night set (`Registry::night_runner`).
    pub runners: BTreeMap<String, String>,
    pub starts: Vec<Starts>,
    pub errors: Vec<crate::display::Shown>,
    pub at: i64,
    /// The local zone, seconds east of UTC.
    pub off: i32,
}

/// Read state.json, the registry's night runners and their starts. The ledger's runs are the
/// caller's, as each surface already holds them (agent-web's `builds::current`).
pub fn sources(runner: &dyn Runner) -> Sources {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut s = Sources {
        at: crate::jobs::now(),
        off: chrono::Local::now().offset().local_minus_utc(),
        ..Default::default()
    };
    let state = schedules::state_path(&home);
    match std::fs::read_to_string(&state)
        .map_err(|e| format!("{}: {e}", state.display()))
        .and_then(|t| schedules::ci_state(&t))
    {
        Ok(ci) => s.ci = ci,
        Err(e) => s.errors.note(format!("schedules-sync: {e}")),
    }
    let night: Vec<&CiRepo> = s.ci.repos.iter().filter(|r| r.night.is_some()).collect();
    if night.is_empty() {
        return s;
    }
    let reg = project_map::Registry::load();
    for r in night {
        match reg.as_ref().and_then(|g| g.night_runner(&r.repo)) {
            Some(n) => {
                s.runners.insert(r.repo.clone(), n);
            }
            None => s.errors.note(format!(
                "registry: {} has a night set but no nightRunner",
                r.repo
            )),
        }
    }
    let names: Vec<&str> = s.runners.values().map(String::as_str).collect();
    let (starts, e) = schedules::runner_starts(&crate::fleet::Paths::from_env(), runner, &names);
    s.starts = starts;
    s.errors.extend(crate::display::Shown::notes(e));
    s
}

/// One pipeline with what its detail needs.
struct Built<'a> {
    row: Pipeline,
    wf: Option<&'a CiWorkflow>,
    title: Option<String>,
    runs: Vec<&'a Run>,
}

/// One workflow file of a repo, before it is read against its runs.
struct File<'a> {
    path: &'a str,
    wf: Option<&'a CiWorkflow>,
    /// `on` or `held`, and the title the night set runs it as.
    night: Option<(&'static str, &'a str)>,
}

fn trigger_word(event: &str) -> &str {
    match event {
        "schedule" => "cron",
        "workflow_dispatch" => "dispatch",
        "pull_request" | "pull_request_target" => "pr",
        "workflow_run" => "after",
        e => e,
    }
}

/// Each file a repo state.json reads has on its base, with its night membership.
fn files_of<'a>(repo: &'a CiRepo, errors: &mut Vec<String>) -> Vec<File<'a>> {
    let mut out: Vec<File> = repo
        .workflows
        .iter()
        .map(|w| File {
            path: &w.path,
            wf: Some(w),
            night: None,
        })
        .chain(repo.unscheduled.keys().map(|p| File {
            path: p,
            wf: None,
            night: None,
        }))
        .collect();
    let Some(n) = &repo.night else {
        return out;
    };
    if let Some(e) = &n.error {
        errors.push(format!("{}: {e}", repo.repo));
    }
    // A `wide` member runs in the same night once the `night` step finished (`step_end`).
    let sets = [("on", &n.night), ("wide", &n.wide), ("held", &n.held)];
    for (word, set) in sets {
        for (name, title) in set {
            match out
                .iter_mut()
                .find(|f| agent_core::caller::base(f.path) == name)
            {
                Some(f) => f.night = Some((word, title.as_str())),
                None => errors.push(format!(
                    "{}: config/ci/nightly.json names {name}, which is not a workflow on {}",
                    repo.repo,
                    base_of(repo)
                )),
            }
        }
    }
    out
}

fn base_of(repo: &CiRepo) -> &str {
    if repo.base.is_empty() {
        "main"
    } else {
        &repo.base
    }
}

/// Build every pipeline from `s` and the ledger's `runs` (settled, as `builds::read` gives them).
fn built<'a>(s: &'a Sources, runs: &'a [Run], errors: &mut Vec<String>) -> Vec<Built<'a>> {
    let mut out = vec![];
    for repo in &s.ci.repos {
        if let Some(e) = repo.error.as_ref().filter(|e| !e.is_empty()) {
            errors.push(format!("{}: {}", repo.repo, e.full()));
        }
        let mine: Vec<&Run> = runs
            .iter()
            .filter(|r| r.repo.eq_ignore_ascii_case(&repo.repo))
            .collect();
        let files: Vec<(File, Vec<&Run>)> = files_of(repo, errors)
            .into_iter()
            .map(|f| {
                let of: Vec<&Run> = mine
                    .iter()
                    .copied()
                    .filter(|r| r.path == f.path)
                    .filter(|r| {
                        f.night
                            .is_none_or(|(_, t)| builds::timed_as(&r.workflow, &r.path) == t)
                    })
                    .collect();
                (f, of)
            })
            .collect();
        let end = step_end(s, &repo.repo, base_of(repo), &files);
        for (f, of) in files {
            out.push(one(s, &repo.repo, base_of(repo), f, of, end));
        }
    }
    // A repo state.json does not read (a Forgejo one) is what the ledger ran: its base is the
    // branch its pushes and crons ran on.
    let mut rest: BTreeMap<(&str, &str, &str), Vec<&Run>> = BTreeMap::new();
    for r in runs.iter().filter(|r| {
        !r.path.starts_with("dynamic/")
            && !s
                .ci
                .repos
                .iter()
                .any(|c| c.repo.eq_ignore_ascii_case(&r.repo))
    }) {
        let path = if r.path.is_empty() {
            &r.workflow
        } else {
            &r.path
        };
        rest.entry((&r.forge, &r.repo, path)).or_default().push(r);
    }
    let mut bases: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for r in rest.values().flatten() {
        if matches!(r.event.as_str(), "push" | "schedule") {
            *bases
                .entry(&r.repo)
                .or_default()
                .entry(&r.branch)
                .or_default() += 1;
        }
    }
    for ((forge, repo, path), of) in rest {
        let base = bases
            .get(repo)
            .and_then(|b| {
                b.iter()
                    .max_by_key(|(name, n)| (**n, std::cmp::Reverse(**name)))
            })
            .map_or("main", |(b, _)| b);
        let f = File {
            path,
            wf: None,
            night: None,
        };
        let mut b = one(s, repo, base, f, of, None);
        b.row.forge = forge.to_string();
        out.push(b);
    }
    out
}

/// When repo `slug`'s `night` step finished on its runner's last start: the last end of its `on`
/// members' dispatch runs on `base` since then. None while one of them still runs or none
/// started, so a `wide` member, which starts only after that step, is not due yet.
fn step_end(s: &Sources, slug: &str, base: &str, files: &[(File, Vec<&Run>)]) -> Option<i64> {
    let fired = s
        .runners
        .get(slug)
        .and_then(|n| s.starts.iter().find(|st| &st.runner == n))
        .and_then(|st| st.fired)?;
    let step: Vec<&Run> = files
        .iter()
        .filter(|(f, _)| f.night.is_some_and(|(w, _)| w == "on"))
        .flat_map(|(_, of)| of.iter().copied())
        .filter(|r| r.started >= fired && r.event == "workflow_dispatch" && r.branch == base)
        .collect();
    if step.iter().any(|r| !r.done()) {
        return None;
    }
    step.iter().map(|r| r.started + r.took.unwrap_or(0)).max()
}

/// One file's row from its runs. Its state, first that holds: `off` held from the night (and no
/// cron of its own); `red` its newest finished run on the base failed; `amber` a start it was
/// due (a cron slot, the night runner's last start; for a `wide` member, the end of the night step,
/// `step_end`) is `LATE_SECS` past with no run since, or
/// its newest base run stopped before a verdict (cancelled), or it is scheduled and nothing
/// finished on the base in the window; `ok` its newest base run passed, or it runs only on
/// branches; `off` nothing ran it. A run that failed only in setup (`Run::setup_only`) is no red
/// and no ok either (`standing`): the row stays `amber`.
fn one<'a>(
    s: &Sources,
    slug: &str,
    base: &str,
    f: File<'a>,
    mut runs: Vec<&'a Run>,
    step_end: Option<i64>,
) -> Built<'a> {
    runs.sort_by(|a, b| b.started.cmp(&a.started).then(b.attempt.cmp(&a.attempt)));
    let crons: &[String] = f.wf.map_or(&[], |w| &w.crons);
    let mut row = pipeline_row(slug, &f, &runs);
    row.on = pipeline_triggers(&runs, crons);

    let (missing_runner, scheduled, late) =
        pipeline_schedule(s, slug, base, &f, &runs, step_end, &mut row);

    let finished = pipeline_history(&runs, base, &mut row);

    let when = |t: i64| schedules::local(t, s.off, "%m-%d %H:%M");
    let held = f.night.is_some_and(|(w, _)| w == "held");
    let (state, mut why) = standing(
        &finished,
        &Standing {
            base,
            off: held && crons.is_empty(),
            late,
            scheduled,
            any_runs: !runs.is_empty(),
        },
        &when,
    );
    row.state = state.into();
    if missing_runner {
        why.push_str(", no night runner read");
    }
    row.why = Shown::note(&why);
    Built {
        row,
        wf: f.wf,
        title: f.night.map(|(_, t)| t.to_string()),
        runs,
    }
}

fn pipeline_row(slug: &str, f: &File, runs: &[&Run]) -> Pipeline {
    let mut row = Pipeline {
        forge: "github".into(),
        repo: slug.to_string(),
        project: project_map::canonical(slug),
        file: f.path.to_string(),
        nightly: f.night.map(|(w, _)| w.to_string()).unwrap_or_default(),
        ..Default::default()
    };
    row.pipeline = Shown::name(&match (f.night, f.wf) {
        (Some((_, t)), _) => t.to_string(),
        (None, Some(w)) if !w.workflow.is_empty() => w.workflow.clone(),
        _ => one_title(runs).unwrap_or_else(|| {
            agent_core::caller::base(f.path)
                .trim_end_matches(".yml")
                .trim_end_matches(".yaml")
                .to_string()
        }),
    });

    row
}

fn pipeline_triggers(runs: &[&Run], crons: &[String]) -> String {
    // The trigger: what started its runs, most first, and `cron` for a schedule not yet run.
    let mut events: BTreeMap<&str, usize> = BTreeMap::new();
    for r in runs {
        *events.entry(trigger_word(&r.event)).or_default() += 1;
    }
    let mut words: Vec<(&str, usize)> = events.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut trigger: Vec<&str> = words.into_iter().map(|(w, _)| w).collect();
    if !crons.is_empty() && !trigger.contains(&"cron") {
        trigger.push("cron");
    }
    trigger.join(", ")
}

fn pipeline_schedule(
    s: &Sources,
    slug: &str,
    base: &str,
    f: &File,
    runs: &[&Run],
    step_end: Option<i64>,
    row: &mut Pipeline,
) -> (bool, bool, Option<i64>) {
    let crons: &[String] = f.wf.map_or(&[], |w| &w.crons);
    let short = slug.rsplit('/').next().unwrap_or(slug);
    // When it is due: a night member by its runner, anything else by its crons.
    let wide = f.night.is_some_and(|(w, _)| w == "wide");
    let on = wide || f.night.is_some_and(|(w, _)| w == "on");
    let start = on
        .then(|| s.runners.get(slug))
        .flatten()
        .and_then(|n| s.starts.iter().find(|st| &st.runner == n));
    if on {
        row.runner = s.runners.get(slug).cloned();
    }
    // The start that meets a due one: the night runner dispatches, a cron slot is a `schedule`
    // run, each on the base. A push, a PR or a branch's gate run says nothing about the miss.
    let mut due = None;
    let mut meets = "schedule";
    if let Some(st) = start {
        meets = "workflow_dispatch";
        row.schedule = st.schedule.clone();
        row.next = st.next;
        row.next_row = st.runner.clone();
        // A `wide` member is due `LATE_SECS` after the night step finished, not after the start.
        let from = if wide { step_end } else { st.fired };
        due = st
            .fired
            .filter(|_| from.is_some_and(|t| t <= s.at - LATE_SECS));
    } else if !crons.is_empty() {
        due = cron_schedule(
            s,
            crons,
            &format!("{short} / {}", f.wf.map_or("", |w| w.workflow.as_str())),
            row,
        );
    }

    let late = due.filter(|d| {
        !runs
            .iter()
            .any(|r| r.started >= *d && r.event == meets && r.branch == base)
    });
    (
        on && start.is_none(),
        start.is_some() || !crons.is_empty(),
        late,
    )
}

fn cron_schedule(s: &Sources, crons: &[String], next_row: &str, row: &mut Pipeline) -> Option<i64> {
    row.schedule = crons
        .iter()
        .map(|c| schedules::cron_words(c, s.off))
        .collect::<Vec<_>>()
        .join("; ");
    row.next = crons
        .iter()
        .filter_map(|c| schedules::cron_next(c, s.at))
        .min();
    row.next_row = next_row.to_string();
    crons
        .iter()
        .filter_map(|c| schedules::cron_prev(c, s.at - LATE_SECS))
        .max()
}

fn pipeline_history<'a>(runs: &[&'a Run], base: &str, row: &mut Pipeline) -> Vec<&'a Run> {
    let t = builds::time_of(runs.iter().copied());
    let finished: Vec<&Run> = runs
        .iter()
        .copied()
        .filter(|r| r.done() && r.result.as_deref() != Some("skipped"))
        .collect();
    row.runs = t.runs;
    row.usual = t.usual.map(|u| u.median);
    row.p90 = t.usual.map(|u| u.p90);
    row.running = t.running;
    row.pass = finished
        .iter()
        .any(|r| agent_core::ci::verdict(r.result.as_deref()).is_some())
        .then_some(t.pass);
    let on_base = finished.iter().find(|r| r.branch == base);
    if let Some(r) = on_base.or(finished.first()) {
        row.last = Some(r.started);
        row.last_id = Some(r.id);
        row.last_result = r.result.clone().unwrap_or_default();
    }

    finished
}

/// What `standing` reads of a row besides its finished runs.
struct Standing<'a> {
    base: &'a str,
    /// Held from the night with no cron of its own.
    off: bool,
    /// The start it was due and has not had since (`LATE_SECS` past).
    late: Option<i64>,
    scheduled: bool,
    any_runs: bool,
}

/// A row's state and why, from its finished runs (newest first) and `Standing`. A red that failed
/// only in setup (`Run::setup_only`, ar-8046) says nothing about the code, so the newest base run
/// before it decides a red, as the fleet crate's src/streaks.rs passes over it; but nothing has tested
/// the code since, so a base run that is the newest and setup-only holds the row at amber, as a
/// cancelled one does, and never at ok.
fn standing(
    finished: &[&Run],
    st: &Standing,
    when: &dyn Fn(i64) -> String,
) -> (&'static str, String) {
    let base = st.base;
    let newest = finished.iter().copied().find(|r| r.branch == base);
    let decided = finished
        .iter()
        .copied()
        .find(|r| r.branch == base && !r.setup_only);
    let verdict = decided.map(|r| agent_core::ci::verdict(r.result.as_deref()));
    if st.off {
        return ("off", "held from the night".to_string());
    }
    if let (Some(r), Some(false)) = (decided, verdict.flatten()) {
        return (
            "red",
            format!("last run on {base} failed {}", when(r.started)),
        );
    }
    if let Some(d) = st.late {
        return ("amber", format!("no run since the start due {}", when(d)));
    }
    if let Some(r) = newest.filter(|r| r.setup_only) {
        return (
            "amber",
            format!(
                "last run on {base} failed only in setup {}",
                when(r.started)
            ),
        );
    }
    match (decided, verdict) {
        (Some(r), Some(None)) => {
            let c = r.result.as_deref().unwrap_or("stopped");
            (
                "amber",
                format!("last run on {base} {c} {}", when(r.started)),
            )
        }
        (_, Some(Some(true))) => ("ok", format!("last run on {base} passed")),
        _ if st.scheduled => ("amber", format!("no finished run on {base} in the window")),
        _ if st.any_runs => ("ok", format!("runs only on branches, none on {base}")),
        _ => ("off", "no run in the window".to_string()),
    }
}

/// The title every run carries, when they share one: a workflow whose runs carry its
/// name. A title that varies (`Tests (affected, <branch>)`) names a run, not the workflow, so
/// the file names it instead.
fn one_title(runs: &[&Run]) -> Option<String> {
    let mut titles = runs.iter().map(|r| &r.workflow);
    let first = titles.next()?;
    titles.all(|t| t == first).then(|| first.clone())
}

/// Every pipeline in `s` against the ledger's `runs`, red first.
pub fn pipelines(s: &Sources, runs: &[Run]) -> Pipelines {
    let mut errors: Vec<String> = s.errors.iter().map(|e| e.full().to_string()).collect();
    let mut rows: Vec<Pipeline> = built(s, runs, &mut errors)
        .into_iter()
        .map(|b| b.row)
        .collect();
    rows.sort_by_cached_key(|r| {
        let lower = |s: &str| s.to_lowercase();
        (
            r.rank(),
            lower(&r.project),
            lower(r.pipeline.full()),
            r.file.clone(),
        )
    });
    let red = rows.iter().filter(|r| r.state == "red").count();
    let held = rows.iter().filter(|r| r.nightly == "held").count();
    let repos = {
        let mut r: Vec<&str> = rows.iter().map(|r| r.repo.as_str()).collect();
        r.sort_unstable();
        r.dedup();
        r.len()
    };
    Pipelines {
        at: s.at,
        summary: crate::display::Shown::sub(&format!(
            "{} pipelines in {repos} repos, {red} red, {held} held from the night",
            rows.len()
        )),
        red,
        rows,
        errors: crate::display::Shown::notes(errors),
    }
}

/// The pipeline `repo` (a slug or project name) and `file` (its path or file name) name.
pub fn detail(s: &Sources, runs: &[Run], repo: &str, file: &str) -> Option<Detail> {
    let b = built(s, runs, &mut vec![]).into_iter().find(|b| {
        (b.row.repo.eq_ignore_ascii_case(repo) || b.row.project == project_map::canonical(repo))
            && (b.row.file == file || b.row.file_name() == file)
    })?;
    let wf = b.wf;
    Some(Detail {
        purpose: wf.and_then(|w| w.purpose.clone()),
        crons: wf.map_or(vec![], |w| {
            Shown::notes(
                (w.crons.iter()).map(|c| format!("{c} ({})", schedules::cron_words(c, s.off))),
            )
        }),
        jobs: Shown::note(&wf.map_or(String::new(), |w| schedules::layers(&w.jobs))),
        night_title: b.title.as_deref().map(Shown::name),
        runs: b
            .runs
            .iter()
            .take(DETAIL_RUNS)
            .map(|r| DetailRun {
                id: r.id,
                attempt: r.attempt,
                started: r.started,
                branch: r.branch.clone(),
                event: r.event.clone(),
                title: r.title.clone(),
                state: r.state.clone(),
                result: r.result.clone(),
                took: r.took,
                link: Link::to(Kind::CiRun, format!("{}/{}", b.row.project, r.id)),
            })
            .collect(),
        row: b.row,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-11-12 12:00 UTC, a Thursday.
    const NOW: i64 = 1_794_484_800;
    const H: i64 = 3600;

    fn iso(t: i64) -> String {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    }

    /// A finished run `age` seconds ago that took 10 minutes: its path, title, event, branch and
    /// conclusion.
    fn run(repo: &str, id: u64, [path, title, event, branch, c]: [&str; 5], age: i64) -> String {
        json!({
            "forge": if repo.starts_with("me/") { "forgejo" } else { "github" },
            "repo": repo, "id": id, "attempt": 1, "workflow": title, "path": path,
            "title": title, "branch": branch, "event": event, "status": "completed",
            "conclusion": c, "created_at": iso(NOW - age), "started_at": iso(NOW - age),
            "ended_at": iso(NOW - age + 600), "url": "u",
        })
        .to_string()
    }

    fn state() -> CiState {
        schedules::ci_state(
            &json!({"repos": [{
                "repo": "Org/game", "base": "main",
                "workflows": [
                    {"path": ".github/workflows/vuln-scan.yml", "name": "Vuln scan",
                     "crons": ["0 9 * * 1"], "purpose": "Scan the lockfiles",
                     "jobs": [{"id": "scan"}, {"id": "file", "needs": ["scan"]}]},
                    {"path": ".github/workflows/gates.yml", "name": "Drop gates",
                     "crons": ["0 6 * * *"]}
                ],
                "unscheduled": {
                    ".github/workflows/test.yml": "s1", ".github/workflows/multi.yml": "s2",
                    ".github/workflows/checks.yml": "s3", ".github/workflows/ios.yml": "s4", ".github/workflows/hd.yml": "s5"
                },
                "night": {"night": {"test.yml": "Tests (all)"},
                          "held": {"multi.yml": "Multi (all)", "gone.yml": "Gone (all)"},
                          "sha": "n1"}
            }]})
            .to_string(),
        )
        .unwrap()
    }

    fn sources(fired: i64) -> Sources {
        Sources {
            ci: state(),
            runners: BTreeMap::from([("Org/game".into(), "game-night".into())]),
            starts: vec![Starts {
                runner: "game-night".into(),
                schedule: "22:00 daily".into(),
                next: Some(NOW + 10 * H),
                fired: Some(fired),
            }],
            at: NOW,
            ..Default::default()
        }
    }

    fn runs(night_age: i64) -> Vec<Run> {
        let (t, hd) = (".github/workflows/test.yml", ".github/workflows/hd.yml");
        let text = [
            run(
                "Org/game",
                1,
                [t, "Tests (all)", "workflow_dispatch", "main", "failure"],
                night_age,
            ),
            run(
                "Org/game",
                2,
                [
                    t,
                    "Tests (affected)",
                    "workflow_dispatch",
                    "feat/a",
                    "success",
                ],
                H,
            ),
            run(
                "Org/game",
                3,
                [
                    ".github/workflows/multi.yml",
                    "Multi (all)",
                    "workflow_dispatch",
                    "main",
                    "failure",
                ],
                20 * H,
            ),
            run(
                "Org/game",
                4,
                [
                    ".github/workflows/checks.yml",
                    "Checks",
                    "pull_request",
                    "feat/a",
                    "failure",
                ],
                2 * H,
            ),
            run(
                "Org/game",
                5,
                [
                    ".github/workflows/checks.yml",
                    "Checks",
                    "pull_request",
                    "feat/b",
                    "success",
                ],
                3 * H,
            ),
            run(
                "Org/game",
                6,
                [
                    ".github/workflows/checks.yml",
                    "Checks",
                    "push",
                    "main",
                    "success",
                ],
                4 * H,
            ),
            run(
                "Org/game",
                7,
                [
                    ".github/workflows/vuln-scan.yml",
                    "Vuln scan",
                    "schedule",
                    "main",
                    "success",
                ],
                3 * 24 * H,
            ),
            run(
                "Org/game",
                8,
                [
                    ".github/workflows/gates.yml",
                    "Drop gates",
                    "schedule",
                    "main",
                    "success",
                ],
                2 * 24 * H,
            ),
            run(
                "Org/game",
                11,
                [hd, "HD tests (a)", "workflow_dispatch", "main", "success"],
                H,
            ),
            run(
                "Org/game",
                12,
                [hd, "HD tests (b)", "workflow_dispatch", "feat/b", "success"],
                2 * H,
            ),
            run(
                "me/home",
                9,
                ["checks.yaml", "checks.yaml", "push", "master", "cancelled"],
                H,
            ),
            run(
                "me/home",
                10,
                [
                    "checks.yaml",
                    "checks.yaml",
                    "pull_request",
                    "fix/x",
                    "success",
                ],
                2 * H,
            ),
        ]
        .join("\n");
        builds::parse(&text, NOW).0
    }

    /// A row's state reason, as the tests read it.
    fn why(r: &Pipeline) -> &str {
        r.why.full()
    }

    fn row<'a>(p: &'a Pipelines, name: &str) -> &'a Pipeline {
        p.rows
            .iter()
            .find(|r| r.pipeline == name)
            .unwrap_or_else(|| panic!("{name}"))
    }

    #[test]
    fn each_workflow_is_a_row_red_first_and_the_night_set_runs_on_its_runner() {
        let p = pipelines(&sources(NOW - 14 * H), &runs(14 * H - 60));
        let order: Vec<(&str, &str)> = p
            .rows
            .iter()
            .map(|r| (r.state.as_str(), r.pipeline.full()))
            .collect();
        assert_eq!(
            order,
            [
                ("red", "Tests (all)"),
                ("amber", "Drop gates"),
                ("amber", "checks.yaml"),
                ("ok", "Checks"),
                ("ok", "hd"),
                ("off", "ios"),
                ("off", "Multi (all)"),
                ("ok", "Vuln scan"),
            ]
        );
        assert_eq!(
            p.summary,
            "8 pipelines in 2 repos, 1 red, 1 held from the night"
        );
        assert_eq!(p.red, 1);

        let t = row(&p, "Tests (all)");
        assert_eq!((t.nightly.as_str(), t.on.as_str()), ("on", "dispatch"));
        assert_eq!(
            (t.schedule.as_str(), t.next),
            ("22:00 daily", Some(NOW + 10 * H))
        );
        assert_eq!(t.runner.as_deref(), Some("game-night"));
        assert_eq!((t.last_id, t.last_result.as_str()), (Some(1), "failure"));
        assert_eq!(
            (t.runs, t.pass),
            (1, Some(0)),
            "the PR's affected run is not the nightly"
        );
        assert!(why(t).starts_with("last run on main failed"), "{}", t.why);
        assert_eq!(
            t.link("next").unwrap().href(),
            "#schedules?q=name:=game-night"
        );
        let last = t.link("last").unwrap().href();
        assert!(
            last.starts_with("#infra/runs/") && last.ends_with("%2F1"),
            "{last}"
        );

        let m = row(&p, "Multi (all)");
        assert_eq!(
            (m.nightly.as_str(), m.why.full()),
            ("held", "held from the night")
        );
        assert_eq!(
            (m.next, m.last_id),
            (None, Some(3)),
            "held: no next, its last run kept"
        );

        let g = row(&p, "Drop gates");
        assert!(
            why(g).starts_with("no run since the start due 11-12 06:00"),
            "{}",
            g.why
        );
        assert_eq!(g.on, "cron");
        // A push on main since the missed slot is no scheduled start: still late. Only a
        // `schedule` run on the base clears it (negative control).
        let mut pushed = runs(28 * H);
        let mut late_push = builds::parse(
            &run(
                "Org/game",
                20,
                [
                    ".github/workflows/gates.yml",
                    "Drop gates",
                    "push",
                    "main",
                    "success",
                ],
                H,
            ),
            NOW,
        )
        .0;
        pushed.append(&mut late_push.clone());
        assert_eq!(
            row(&pipelines(&sources(NOW - 29 * H), &pushed), "Drop gates").state,
            "amber"
        );
        late_push[0].event = "schedule".into();
        let mut cleared = runs(28 * H);
        cleared.append(&mut late_push);
        assert_eq!(
            row(&pipelines(&sources(NOW - 29 * H), &cleared), "Drop gates").state,
            "ok"
        );
        let v = row(&p, "Vuln scan");
        assert_eq!(
            (v.schedule.as_str(), v.next),
            ("09:00 Mon", Some(NOW + 4 * 24 * H - 3 * H))
        );
        assert_eq!(
            v.link("next").unwrap().href(),
            "#schedules?q=name:=%22game%20%2F%20Vuln%20scan%22"
        );

        let c = row(&p, "Checks");
        assert_eq!(
            (c.on.as_str(), c.last_id, c.pass),
            ("pr, push", Some(6), Some(66))
        );
        assert_eq!(
            c.vals("trigger"),
            [Val::Text("pr".into()), Val::Text("push".into())]
        );

        let f = row(&p, "checks.yaml");
        assert_eq!(
            (f.forge.as_str(), f.why.full()),
            ("forgejo", "last run on master cancelled 11-12 11:00")
        );
        assert_eq!(row(&p, "ios").why, "no run in the window");
        assert_eq!(
            row(&p, "Checks").file,
            ".github/workflows/checks.yml",
            "one title names it"
        );
        assert_eq!(
            row(&p, "hd").last_id,
            Some(11),
            "titles that vary: the file names it"
        );
        assert_eq!(
            p.errors,
            ["Org/game: config/ci/nightly.json names gone.yml, which is not a workflow on main"]
        );
    }

    #[test]
    fn a_wide_member_is_in_the_night_as_its_own_step() {
        let repo: CiRepo = serde_json::from_value(json!({
            "repo": "Org/game", "base": "main",
            "unscheduled": {".github/workflows/test.yml": "s1", ".github/workflows/hd.yml": "s2",
                            ".github/workflows/soak.yml": "s3"},
            "night": {"night": {"test.yml": "Tests (all)"}, "wide": {"hd.yml": "HD (all)"},
                      "held": {"soak.yml": "Soak (all)"}, "sha": "n1"}
        }))
        .unwrap();
        let mut errors = vec![];
        let night: Vec<_> = files_of(&repo, &mut errors)
            .iter()
            .map(|f| (agent_core::caller::base(f.path), f.night))
            .collect();
        assert_eq!(
            night,
            [
                ("hd.yml", Some(("wide", "HD (all)"))),
                ("soak.yml", Some(("held", "Soak (all)"))),
                ("test.yml", Some(("on", "Tests (all)"))),
            ]
        );
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn a_wide_member_is_due_after_the_night_step_finished_not_after_the_start() {
        let mut s = sources(NOW - 6 * H);
        s.ci.repos[0].night.as_mut().unwrap().wide =
            BTreeMap::from([("hd.yml".to_string(), "HD (all)".to_string())]);
        // The night step's one run, `age` ago: it ends 10 minutes later unless it still runs.
        let core = |age: i64, done: bool| {
            let t = ".github/workflows/test.yml";
            let text = run(
                "Org/game",
                1,
                [t, "Tests (all)", "workflow_dispatch", "main", "success"],
                age,
            );
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            if !done {
                v["status"] = json!("in_progress");
                v["conclusion"] = serde_json::Value::Null;
                v["ended_at"] = serde_json::Value::Null;
            }
            v.to_string()
        };
        let hd = |text: &str| {
            let p = pipelines(&s, &builds::parse(text, NOW).0);
            let r = row(&p, "HD (all)");
            (r.nightly.clone(), r.runner.clone(), r.why.clone())
        };
        // The step ended 3h10 ago: past LATE_SECS with no HD run, so it is late.
        let (word, runner, why) = hd(&core(3 * H + 1200, true));
        assert_eq!(
            (word.as_str(), runner.as_deref()),
            ("wide", Some("game-night"))
        );
        assert!(
            why.full().starts_with("no run since the start due"),
            "{why}"
        );
        // Negative controls: the step ended 2h50 ago, still runs 4h in, or never started.
        for text in [core(3 * H, true), core(4 * H, false), String::new()] {
            let (_, _, why) = hd(&text);
            assert!(!why.full().starts_with("no run since"), "{why}");
        }
    }

    #[test]
    fn a_night_member_is_late_when_its_runner_started_hours_ago_and_no_run_followed() {
        let late = pipelines(&sources(NOW - 4 * H), &runs(28 * H));
        let t = row(&late, "Tests (all)");
        assert_eq!(t.state, "red", "a red last run outranks late");
        let mut green = runs(28 * H);
        let one = green.iter_mut().find(|r| r.id == 1).unwrap();
        one.result = Some("success".into());
        let late = pipelines(&sources(NOW - 4 * H), &green);
        let t = row(&late, "Tests (all)");
        assert_eq!(t.state, "amber");
        assert!(
            why(t).starts_with("no run since the start due 11-12 08:00"),
            "{}",
            t.why
        );
        // Negative control: the run that followed the start clears it.
        let on_time = pipelines(&sources(NOW - 29 * H), &green);
        assert_eq!(row(&on_time, "Tests (all)").state, "ok");
        // A runner the registry does not name leaves the row unscheduled, and says so.
        let mut s = sources(NOW - 4 * H);
        s.runners.clear();
        let t = pipelines(&s, &green)
            .rows
            .into_iter()
            .find(|r| r.pipeline == "Tests (all)")
            .unwrap();
        assert_eq!(
            (t.schedule.as_str(), t.next, t.state.as_str()),
            ("", None, "ok")
        );
        assert!(why(&t).ends_with(", no night runner read"), "{}", t.why);
    }

    #[test]
    fn a_red_that_failed_only_in_setup_is_not_a_red_row_and_the_run_before_it_decides() {
        let night = 14 * H - 60;
        let at = sources(NOW - 14 * H);
        let mut r = runs(night);
        // Negative control: the same red, not stamped, is the red row it always was.
        assert_eq!(row(&pipelines(&at, &r), "Tests (all)").state, "red");
        r.iter_mut().find(|r| r.id == 1).unwrap().setup_only = true;
        let p = pipelines(&at, &r);
        let t = row(&p, "Tests (all)");
        assert_eq!(t.state, "amber");
        assert!(
            why(t).starts_with("last run on main failed only in setup"),
            "{}",
            t.why
        );
        assert_eq!((t.last_id, t.last_result.as_str()), (Some(1), "failure"));
        assert_eq!(p.red, 0);
        // An older green does not make it ok: nothing has tested the code since, as after a cancelled run.
        let mut old = r.iter().find(|r| r.id == 1).unwrap().clone();
        old.id = 9;
        old.setup_only = false;
        old.result = Some("success".into());
        old.started -= 20 * H;
        r.push(old);
        let p = pipelines(&at, &r);
        assert_eq!(row(&p, "Tests (all)").state, "amber");
        // A real red newer than that green is red again.
        r.iter_mut().find(|r| r.id == 1).unwrap().setup_only = false;
        assert_eq!(row(&pipelines(&at, &r), "Tests (all)").state, "red");
    }

    /// This account's pipelines as JSON: `cargo test real_pipelines -- --ignored --nocapture`;
    /// `SCHEDULES_STATE` and `PROJECT_MAP_FILE` point it at another state.json and registry.
    #[test]
    #[ignore = "reads this account's state and timers; a proof run by hand"]
    fn real_pipelines() {
        let b = builds::read(&builds::Paths::from_env(), None, crate::jobs::now());
        let s = super::sources(&crate::session_actions::System);
        let p = pipelines(&s, &b.rows);
        println!("{}", serde_json::to_string(&p).unwrap());
    }

    #[test]
    fn an_opened_pipeline_has_its_purpose_crons_jobs_and_its_own_runs() {
        let (s, r) = (sources(NOW - 14 * H), runs(14 * H - 60));
        let d = detail(&s, &r, "org/GAME", "vuln-scan.yml").unwrap();
        assert_eq!(
            d.purpose.as_ref().map(Shown::full),
            Some("Scan the lockfiles")
        );
        assert_eq!(d.crons, ["0 9 * * 1 (09:00 Mon)"]);
        assert_eq!(
            d.jobs.full(),
            schedules::layers(&s.ci.repos[0].workflows[0].jobs)
        );
        let t = detail(&s, &r, "Org/game", ".github/workflows/test.yml").unwrap();
        assert_eq!(t.night_title.as_ref().map(Shown::full), Some("Tests (all)"));
        let ids: Vec<u64> = t.runs.iter().map(|r| r.id).collect();
        assert_eq!(ids, [1]);
        assert!(t.runs[0].link.href().starts_with("#infra/runs/"));
        assert!(detail(&s, &r, "Org/game", "nope.yml").is_none());
    }

    #[test]
    fn a_pipelines_last_runs_filter_by_facet_chip_and_word() {
        use crate::table::View;
        let r = |id: u64, branch: &str, c: Option<&str>, title: &str| DetailRun {
            id,
            attempt: 1,
            started: NOW - id as i64 * H,
            branch: branch.into(),
            event: "push".into(),
            title: crate::display::Shown::title(title),
            state: "running".into(),
            result: c.map(str::to_string),
            took: Some(600),
            link: Link::to(Kind::CiRun, format!("game/{id}")),
        };
        let runs = [
            r(1, "main", Some("success"), "bump deps"),
            r(2, "fix/gate", Some("failure"), "fix the gate"),
            r(3, "main", None, "nightly"),
        ];
        let ids = |v: View| -> Vec<u64> { v.summary(&runs).0.iter().map(|r| r.id).collect() };
        assert_eq!(
            ids(View::new::<DetailRun>("branch:main", "", "", "")),
            [1, 3]
        );
        assert_eq!(ids(View::new::<DetailRun>("", "failed", "", "")), [2]);
        assert_eq!(
            ids(View::new::<DetailRun>("result:running", "", "", "")),
            [3],
            "no conclusion reads as its state"
        );
        assert_eq!(ids(View::new::<DetailRun>("gate", "", "", "")), [2]);
    }
}
