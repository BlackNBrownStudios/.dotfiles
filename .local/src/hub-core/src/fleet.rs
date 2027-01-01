//! The agentctl runners, read once for both surfaces (Sessions' Runners inner tab on agent-web and
//! the hub TUI): who is working, what each runner did, and how the two judges
//! call it. What it costs (the
//! accounts, where the tokens go) is `crate::costs`. Nothing here keeps a
//! copy; each part reads the file or series its writer owns:
//!
//! | part         | source                                                                   |
//! |--------------|--------------------------------------------------------------------------|
//! | workers      | `~/.config/agentctl/agents/*.conf`, agentctl's `runs.jsonl`, each runner's `<INBOX>/activity.log` and standing hold `held_since`/`held_why` (`agent-core proof`), and the user timers (else the runner's own status `next=`); what each runner spent is `crate::costs` |
//! | who          | the workers with no timer and the leads, one row each, tiered (a scheduled runner is a Schedules row); a lead counts the `state.json` live sessions it oversees (`who::build`) |
//! | legend       | `~/.config/agentctl/lanes.tsv`, each row kind (lead, a lane) to what it means (`who::legend`) |
//! | registry     | each conf's KIND, ROLE, MODEL, PROMPT and EFFECT, its role's `roles/<role>.role`, the tail of agentctl-run's `calls.jsonl`, and nightly-measure.conf's Langfuse project for the call links |
//! | dispatch     | the tail of fleet-dispatch's `verdicts.jsonl`, and its day on the chain record (`ingest.jsonl`) |
//! | judges       | `judge-eval --all --json` in process (fleet's `judge_eval::cli::report_json`), the one scorer (`~/.local/src/docs/judges.md`): the answer judge's tiles and each judge's per-rule table |
//!
//! Each part but `who` and `legend` is the module of its name; `who` holds both.
//!
//! One runner's page (`#sessions/runners/<name>`, read only when opened) is `runner::read`.
//!
//! Every part is a file read, fresh each time (judge-eval takes seconds, so agent-web keeps the read).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeZone};
use serde::Serialize;

use agent_core::conf::{assignments, kv, langfuse_sessions, secret};
use agent_core::settings;

use crate::costs::DAY;
use crate::display::Shown;
use crate::jobs::systemd::AGENTCTL_PREFIX;
use crate::jobs::{self, Job, State};

mod dispatch;
mod judges;
mod lists;
pub mod page;
mod registry;
pub mod runner;
pub mod who;
mod workers;

pub use dispatch::{dispatch_counts, verdicts, Dispatch, Verdict};
pub(crate) use dispatch::{read_dispatch, record_day};
pub use judges::{
    judge_eval, judge_prompts, judges, AskVerdict, Cell, Eval, Judge, JudgeWeek, Judges,
    RunnerScore, Score, ASK_FILTERS,
};
pub use registry::{calls, parse_conf, parse_role, Call, Calls, Conf, Registry};
pub(crate) use registry::{calls_of, layer, parse_call, read_confs};
use registry::{conf_path, is_on, read_calls, read_roles, registry};
pub use workers::{activity_parts, parse_activity, workers, Outcome, Worker};
use workers::{dress, last_activity, read_held, spent_24h};
pub(crate) use workers::{word_ok, ACTIVITY_TAIL};

const WEEK: i64 = 7 * DAY;

#[derive(Clone, Debug)]
pub struct Paths {
    /// agentctl's runner configs, one `<name>.conf` each (agentctl's `CONFIG_DIR`).
    pub agents: PathBuf,
    /// The settings layer whose override turns a runner on or off over its conf.
    pub settings: settings::Paths,
    pub jobs: jobs::Paths,
    pub dispatch: PathBuf,
    /// agentctl's role files, `<role>.role` each.
    pub roles: PathBuf,
    /// agentctl-run's one line per model call (`AGENTCTL_CALLS` overrides it, as agentctl-run's).
    pub calls: PathBuf,
    /// The notes CLI's state dir, which holds the chain event log (`ingest.jsonl`).
    pub notes_state: PathBuf,
    /// fleet-sessions' `state.json`: the live sessions a lead row counts.
    pub state: PathBuf,
    /// agentctl's `lanes.tsv`: what each KIND in the table means, the legend above it.
    pub lanes: PathBuf,
    /// `agent-usage fleet-cost`'s file: COST 24H per runner.
    pub fleet_cost: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = agent_core::paths::home_or_empty();
        let jobs = jobs::Paths::from_env();
        Paths {
            agents: home.join(".config/agentctl/agents"),
            settings: layer(),
            roles: home.join(".config/agentctl/roles"),
            calls: std::env::var_os("AGENTCTL_CALLS")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| jobs.agentctl.join("calls.jsonl")),
            jobs,
            dispatch: agent_core::store::dispatch_dir(),
            notes_state: agent_core::paths::home_state("notes"),
            state: crate::boards::fleet_state(),
            lanes: home.join(".config/agentctl/lanes.tsv"),
            fleet_cost: crate::boards::fleet_cost(),
        }
    }
}

#[derive(Serialize, Debug, Default, Clone)]
pub struct Fleet {
    /// When the files were read, unix seconds.
    pub at: i64,
    /// `<part>: <why>` for each part that could not be read; the rest still show.
    pub errors: Vec<Shown>,
    pub workers: Vec<Worker>,
    /// Sessions' Runners table: the runners by tier (`who`).
    pub who: Vec<who::Who>,
    /// The line over that table counting the live sessions no lead oversees (`who::unled`),
    /// empty when every one has a lead.
    pub unled: Shown,
    /// The line above the table, one `kind meaning` per kind (`who::legend`).
    pub legend: Vec<Shown>,
    pub dispatch: Dispatch,
    pub judge: Judge,
}

/// Every part, read fresh.
pub fn files(paths: &Paths) -> Fleet {
    files_with(paths, judge_eval(paths))
}

/// Every part but judge-eval's, read fresh, with judge-eval's answer given.
pub fn files_with(paths: &Paths, judge_eval: Result<String, String>) -> Fleet {
    let at = jobs::now();
    let mut errors = vec![];
    let (confs, e) = read_confs(&paths.agents, &paths.jobs.agentctl, &paths.settings);
    errors.extend(e.into_iter().map(|e| format!("workers: {e}")));
    let (runs, e) = jobs::agentctl_runs(&paths.jobs, at - WEEK);
    errors.extend(e.into_iter().map(|e| format!("workers: {e}")));
    let timers = jobs::timer_starts().unwrap_or_else(|e| {
        errors.push(format!("timers: {e}"));
        HashMap::new()
    });
    let activity: HashMap<String, Outcome> = confs.iter().filter_map(last_activity).collect();
    let held: HashMap<String, (i64, String)> = confs
        .iter()
        .filter_map(|c| Some((c.runner.clone(), read_held(&c.inbox)?)))
        .collect();
    let roles = read_roles(&paths.roles, &confs);
    let calls = read_calls(paths, at, &mut errors);
    let (judge, evals, scores) = match judge_eval.and_then(|t| judges(&t)) {
        Ok(x) => x,
        Err(e) => {
            errors.push(format!("judges: {e}"));
            Default::default()
        }
    };
    let regs: HashMap<String, Registry> = confs
        .iter()
        .map(|c| (c.runner.clone(), registry(c, &roles, &calls, &evals)))
        .collect();
    let spent = spent_24h(paths, at, &mut errors);
    let mut workers = workers(confs, &runs, &activity, &timers, at);
    for w in &mut workers {
        dress(w, paths, &spent, &regs, &scores, &held);
    }
    let sessions = read_sessions(paths, &mut errors);
    let who = who::build(&workers, &sessions, at);
    let unled = who::unled(&workers, &sessions);
    let mut legend = who::legend(&paths.lanes);
    legend.push(Shown::note(crate::fleet_cost::FLEET_LEGEND));
    let dispatch = read_dispatch(paths, at, &mut errors);
    Fleet {
        at,
        errors: Shown::notes(errors),
        workers,
        who,
        unled,
        legend,
        dispatch,
        judge,
    }
}

/// The sessions state file as JSON, or null with what went wrong.
fn read_sessions(paths: &Paths, errors: &mut Vec<String>) -> serde_json::Value {
    match std::fs::read_to_string(&paths.state) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            errors.push(format!("sessions: {e}"));
            serde_json::Value::Null
        }),
        Err(e) => {
            errors.push(format!("sessions: {}: {e}", paths.state.display()));
            serde_json::Value::Null
        }
    }
}

pub(crate) fn local_minute(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Unix seconds from RFC 3339 (`date -Is`) or agent-ask's `%Y-%m-%dT%H:%M:%S%z` (no colon).
pub fn ts(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .or_else(|_| DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z"))
        .ok()
        .map(|d| d.timestamp())
}

/// The last `max` bytes of a file, from the first whole line, and whether that cut anything.
/// A missing file is empty: a fresh install has no log yet.
pub(crate) fn tail(p: &Path, max: u64) -> Result<(String, bool), String> {
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    let mut f = match std::fs::File::open(p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((String::new(), false)),
        Err(e) => return Err(err(e)),
    };
    let len = f.metadata().map_err(err)?.len();
    let from = len.saturating_sub(max);
    f.seek(SeekFrom::Start(from)).map_err(err)?;
    let mut buf = vec![];
    f.read_to_end(&mut buf).map_err(err)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if from == 0 {
        return Ok((text, false));
    }
    Ok((
        text.split_once('\n')
            .map(|(_, r)| r.to_string())
            .unwrap_or_default(),
        true,
    ))
}

#[cfg(test)]
mod tests;
