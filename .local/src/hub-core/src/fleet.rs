//! The agentctl runners, read once for both surfaces (Sessions' Runners inner tab on agent-web and
//! the hub TUI, and Log's Judges): who is working, what each runner did, and how the two judges
//! call it. What it costs (the
//! accounts, where the tokens go) is `crate::costs`. Nothing here keeps a
//! copy; each part reads the file or series its writer owns:
//!
//! | part         | source                                                                   |
//! |--------------|--------------------------------------------------------------------------|
//! | workers      | `~/.config/agentctl/agents/*.conf`, agentctl's `runs.jsonl`, each runner's `<INBOX>/activity.log` and standing hold `held_since`/`held_why` (agent-proof), and the user timers (else the runner's own status `next=`); what each runner spent is `crate::costs` |
//! | who          | the workers, one row each, tiered; a lead counts the `state.json` live sessions it oversees (`who::build`) |
//! | legend       | `~/.config/agentctl/lanes.tsv`, each row kind (lead, a lane) to what it means (`who::legend`) |
//! | registry     | each conf's KIND, ROLE, MODEL, PROMPT and EFFECT, its role's `roles/<role>.role`, the tail of agentctl-run's `calls.jsonl`, and nightly-measure.conf's Langfuse project for the call links |
//! | dispatch     | the tail of fleet-dispatch's `verdicts.jsonl` and `log.md`                |
//! | judges       | `judge-eval --all --json`, the one scorer (`~/.local/src/docs/judges.md`): the answer judge's tiles and each judge's per-rule table |
//!
//! One runner's page (`#sessions/runners/<name>`, read only when opened) is `runner::read`.
//!
//! Every part is a file read, fresh each time (judge-eval takes seconds, so agent-web keeps the read).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};

use crate::jobs::systemd::AGENTCTL_PREFIX;
use crate::jobs::{self, Job, State};
use crate::table::{Row, Summary, Val, View};

pub mod runner;
pub mod who;

const DAY: i64 = 24 * 3600;
const WEEK: i64 = 7 * DAY;
/// Verdicts listed, newest first.
const RECENT_VERDICTS: usize = 30;
/// How much of the end of each append-only log is read. verdicts.jsonl grows about 400 bytes a
/// verdict, so 1 MiB is several weeks; a tail that still starts inside the week says so.
const VERDICT_TAIL: u64 = 1 << 20;
pub(crate) const LOG_TAIL: u64 = 256 << 10;
pub(crate) const ACTIVITY_TAIL: u64 = 16 << 10;
/// calls.jsonl holds up to 4 KB of raw reply a line; the busiest lane (dispatch-judge, about 100
/// calls a day) writes well under 1 MiB a day.
const CALLS_TAIL: u64 = 2 << 20;
/// Calls listed under a runner's row, newest first; the rest are `agentctl-run` lines on disk.
const RECENT_CALLS: usize = 5;

#[derive(Clone, Debug)]
pub struct Paths {
    /// agentctl's runner configs, one `<name>.conf` each (agentctl's `CONFIG_DIR`).
    pub agents: PathBuf,
    pub jobs: jobs::Paths,
    pub dispatch: PathBuf,
    /// agentctl's role files, `<role>.role` each.
    pub roles: PathBuf,
    /// agentctl-run's one line per model call (`AGENTCTL_CALLS` overrides it, as agentctl-run's).
    pub calls: PathBuf,
    /// The judge scorer; `JUDGE_EVAL` overrides it (tests, a checkout).
    pub judge_eval: String,
    /// The notes CLI's state dir, which holds the ingest record (`ingest.jsonl`).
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
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let jobs = jobs::Paths::from_env();
        Paths {
            agents: home.join(".config/agentctl/agents"),
            roles: home.join(".config/agentctl/roles"),
            calls: std::env::var_os("AGENTCTL_CALLS")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| jobs.agentctl.join("calls.jsonl")),
            jobs,
            dispatch: crate::boards::dispatch_dir(),
            judge_eval: std::env::var("JUDGE_EVAL").unwrap_or_else(|_| "judge-eval".into()),
            notes_state: agent_core::paths::state_home().join("notes"),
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
    pub errors: Vec<String>,
    pub workers: Vec<Worker>,
    /// Sessions' Runners table: the runners by tier (`who`).
    pub who: Vec<who::Who>,
    /// The line over that table counting the live sessions no lead oversees (`who::unled`),
    /// empty when every one has a lead.
    pub unled: String,
    /// The line above the table, one `kind meaning` per kind (`who::legend`).
    pub legend: Vec<String>,
    pub dispatch: Dispatch,
    pub judge: Judge,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Worker {
    pub name: String,
    pub lane: String,
    pub description: String,
    pub schedule: String,
    pub enabled: bool,
    /// Set while its unit runs.
    pub running_since: Option<i64>,
    /// "running", "idle" or "off", one each; a failure in the last 24h is `failed_24h`, which
    /// can sit on any of them.
    pub state: String,
    /// How long a run usually takes: the 90th percentile of the week's finished runs, seconds.
    /// None under `USUAL_RUNS` of them.
    pub usual_s: Option<i64>,
    /// It is running, and has been for longer than `usual_s` and `OVERDUE_FLOOR_S`.
    pub overdue: bool,
    /// Its newest finished run in the week, else its newest activity line.
    pub last: Option<Outcome>,
    pub runs_24h: u32,
    pub failed_24h: u32,
    /// The newest activity.log line: the runner's own word on why.
    pub why: Option<Outcome>,
    /// The standing hold `lib/agent-proof.sh` writes in its state dir: `held_since`, its first
    /// BLOCKED pass of an unbroken run, and `held_why`, the latest one's reason. None when not held.
    pub held_since: Option<i64>,
    pub held_why: String,
    pub next: Option<i64>,
    /// A call's CALLER: the runner (or program) that makes it.
    pub called_by: Option<String>,
    /// What the row opens to: how the runner is defined and what its calls did.
    pub registry: Registry,
    /// Its cost over the last 24h, `fleet_cost`'s by_runner; None when it has no priced sessions there.
    pub cost_24h: Option<f64>,
    /// Part of `cost_24h` is estimated from tokens.
    pub cost_estimated: bool,
    /// Its lane's counted score from judge-eval; None when judge-eval lists no such lane.
    pub score: Option<RunnerScore>,
    /// The extras block its page draws, the conf's `DETAIL=` (`runner::DETAILS`); empty for none.
    /// The judge tiles link to the runner whose block they summarise.
    pub detail: String,
    /// Its page carries its instructions (`Conf::instructed`): Log's Judges links it.
    pub instructed: bool,
    /// 1 for a supervisor (the conf's `TIER=1`), else 2.
    pub tier: u8,
    /// The live sessions a tier 1 runner counts: `sessions` or `dispatched` (the conf's `OVERSEES=`).
    pub oversees: String,
}

/// The runner whose page draws the `detail` extras block (`DETAIL=` in its conf), for a link
/// from a summary of that block; None when no conf names it.
pub fn page_for<'a>(workers: &'a [Worker], detail: &str) -> Option<&'a str> {
    workers
        .iter()
        .find(|w| w.detail == detail)
        .map(|w| w.name.as_str())
}

/// Fewer finished runs than this in the week say nothing about a usual length.
const USUAL_RUNS: usize = 3;
/// One run in ten passes `usual_s` by definition, so a run this short is never overdue: a
/// three-second runner would otherwise jump the table for a moment at every slow start.
const OVERDUE_FLOOR_S: i64 = 60;

/// A lane's score over a window as judge-eval counts and words it (its `score_7d`), never
/// model-written: the cell text and the title that says what it counted.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct RunnerScore {
    /// "93% untouched", "n<30" under the bar, "-" for a lane with no counted outcome.
    pub text: String,
    /// "7d, 41 of 44 right, 3 pending, triage-untouched".
    pub title: String,
}

/// One runner as its conf defines it (`~/.config/agentctl/README.md`, "What an agent is"), and
/// its model calls from agentctl-run's ledger.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Registry {
    /// call, oneshot or persistent.
    pub kind: String,
    /// The words `agentctl list --md` uses: its schedule, "called by its caller", ...
    pub trigger: String,
    pub role: String,
    /// The role's ROLE_DESC and its capabilities ("write no, task no, bash no, mcp none").
    pub role_desc: String,
    pub caps: String,
    /// MODEL as pinned; empty when the conf pins none.
    pub model: String,
    pub effect: String,
    /// PROMPT, the git-tracked prompt file; empty for a runner whose prompt is in its script.
    pub prompt: String,
    pub calls: Calls,
    /// judge-eval's block, for a judge lane.
    pub eval: Option<Eval>,
}

/// A runner's model calls in calls.jsonl: the last day's counts, and the newest few.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Calls {
    pub n_24h: u32,
    /// Exit not 0, or the json result said is_error.
    pub errors_24h: u32,
    /// Summed from each call's own json result, so it covers the short calls whose OTel export
    /// never lands (judges plan, phase 1). None with no call in the day.
    pub cost_24h: Option<f64>,
    /// Input, output and cache tokens together.
    pub tokens_24h: u64,
    pub p95_ms: Option<u64>,
    /// The prompt the newest call ran under (its git blob, short).
    pub prompt_sha: String,
    pub recent: Vec<Call>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub at: i64,
    pub ms: u64,
    pub ok: bool,
    pub model: String,
    pub cost: Option<f64>,
    pub tokens: u64,
    /// Its Langfuse session, when nightly-measure.conf names the project; else empty.
    pub link: String,
}

/// One judge lane from judge-eval, under its current prompt.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Eval {
    pub prompt_sha: String,
    #[serde(default)]
    pub live: Vec<String>,
    pub total: Score,
    #[serde(default)]
    pub rules: Vec<Score>,
}

/// judge-eval's numbers for one rule (or the lane's total), as it gives them.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Score {
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub verdicts: u32,
    #[serde(default)]
    pub errors: u32,
    #[serde(default)]
    pub scored: u32,
    pub precision: Option<f64>,
    pub false_defer_pct: Option<f64>,
    #[serde(default)]
    pub live: bool,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    /// WORKED, NOOP, FAILED, or systemd's word when the unit itself failed.
    pub word: String,
    /// false failed, true passed, None neither (BLOCKED).
    pub ok: Option<bool>,
    pub at: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Verdict {
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub reason: String,
    pub tier: Option<f64>,
    pub clear: Option<bool>,
    /// RFC 3339 as written; `ts` is it in unix seconds.
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub ts: i64,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Dispatch {
    pub recent: Vec<Verdict>,
    pub counts_24h: BTreeMap<String, u32>,
    pub counts_7d: BTreeMap<String, u32>,
    /// The read tail starts inside the week, so `counts_7d` is a floor.
    pub partial: bool,
    /// log.md's lines in the last day, by verb: started, reaped, filled, settled.
    pub log_24h: BTreeMap<String, u32>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Judge {
    /// Answered, and the human's answer (or the review of a live answer) matched.
    pub agree: u32,
    pub disagree: u32,
    /// The judge said this one is the human's ("asks-you").
    pub deferred: u32,
    /// Judged, still waiting on the human.
    pub pending: u32,
    /// Answered in the session as free text naming no option, which no call can match.
    pub unscored: u32,
    /// agree / (agree + disagree) in percent, and Cohen's kappa; null with nothing scored.
    pub precision: Option<f64>,
    pub kappa: Option<f64>,
    /// The judge prompt the counts are under (its git blob, short).
    pub prompt: String,
    /// The last 7 days under any prompt, what a reader asks first.
    pub week: JudgeWeek,
    /// Every verdict, newest first and under any prompt, as judge-eval lists them; after
    /// [`Judge::view`], the ones a surface lists.
    pub verdicts: Vec<AskVerdict>,
    /// One per type and impact level under the current prompt, as judge-eval scores them.
    pub cells: Vec<Cell>,
    /// The verdicts' table controls, counted over every verdict: set by [`Judge::view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
}

impl Judge {
    /// Page `page` of `per` of the verdicts `view` keeps, with the summary over all of them.
    pub fn view(&mut self, view: &View, page: usize, per: usize) {
        let all = std::mem::take(&mut self.verdicts);
        let (mut shown, mut table) = view.summary(&all);
        crate::table::page(&mut shown, &mut table, page, per);
        self.verdicts = shown.into_iter().cloned().collect();
        self.table = Some(table);
    }
}

/// judge-eval's numbers for one type at one impact level (self, repo, fleet): what a
/// promotion is weighed on. A live cell scores only the answers the human reviewed (`audited`).
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Cell {
    /// Empty for a verdict that recorded no type or no level.
    #[serde(rename = "type")]
    pub kind: String,
    pub level: String,
    pub verdicts: u32,
    pub scored: u32,
    pub pending: u32,
    /// In percent, with its Wilson 95% interval; null with nothing scored.
    pub precision: Option<f64>,
    pub precision_lo: Option<f64>,
    pub precision_hi: Option<f64>,
    pub live: bool,
    pub audited: u32,
    /// The share of its verdicts a Fleet floor raised above the judge's own rating.
    pub level_raised_pct: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct JudgeWeek {
    /// Asks the judge really answered, in percent of its verdicts.
    pub live_pct: Option<f64>,
    /// Asks it answered or would answer.
    pub coverage: Option<f64>,
    pub precision: Option<f64>,
}

/// The answer judge's filters on its verdict list, the first showing them all: its state tiles.
pub const ASK_FILTERS: [&str; 5] = ["all", "answered", "would answer", "passed", "wrong"];

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct AskVerdict {
    pub id: String,
    pub project: String,
    pub question: String,
    /// The class of the question, on verdicts that record one.
    #[serde(rename = "type")]
    pub kind: String,
    pub rule: String,
    /// answered, would answer, passed or error.
    pub said: String,
    /// The option it answered or would answer.
    pub judge: String,
    pub reason: String,
    /// The quote from the ask behind the call.
    pub evidence: String,
    /// What the human did: their answer, kept, or pending.
    pub you: String,
    /// right, wrong, needless (a pass where the human took the recommendation), pending or -.
    pub score: String,
    pub at: Option<i64>,
}

impl AskVerdict {
    /// Whether this row is under one of `ASK_FILTERS`.
    pub fn shown(&self, filter: &str) -> bool {
        match filter {
            "all" => true,
            "wrong" => self.score == "wrong",
            said => self.said == said,
        }
    }
}

impl Row for AskVerdict {
    const COLUMNS: &'static [&'static str] =
        &["when", "project", "type", "said", "question", "why", "you"];
    const STATES: &'static [&'static str] = &ASK_FILTERS;
    const FACETS: &'static [&'static str] = &[];
    const LEAD: &'static str = "question";
    const GLANCE: &'static [&'static str] = &["said", "why", "you"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("answered", "the judge answered the ask"),
        ("would answer", "it would have answered, had it been live"),
        ("passed", "it left the ask to you"),
        ("wrong", "your answer was not the judge's"),
    ];
    const TONES: &'static [(&'static str, crate::vocab::Level)] =
        &[("wrong", crate::vocab::Level::Bad)];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "when" => self.at.map_or(Val::None, |t| Val::Num(t as f64)),
            "project" => text(&self.project),
            "type" => text(if self.kind.is_empty() {
                &self.rule
            } else {
                &self.kind
            }),
            "said" => text(&self.said),
            "question" => text(&self.question),
            "why" => Val::Text(
                [&self.rule, &self.evidence, &self.reason]
                    .map(|s| s.as_str())
                    .join(" "),
            ),
            "you" => text(&self.you),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.shown(state)
    }
}

/// Every part, read fresh.
pub fn files(paths: &Paths) -> Fleet {
    files_with(paths, judge_eval(paths))
}

/// `judge-eval --all --json`, the slow part (seconds): agent-web keeps it and hands it to
/// `files_with` and `runner::read_with`, so only the files are read per request.
pub fn judge_eval(paths: &Paths) -> Result<String, String> {
    let out = run_judge_eval(paths, &["--all", "--json"])?;
    if !out.status.success() {
        return Err(format!("{} exited {}", paths.judge_eval, out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `judge-eval prompts <lane>`, about 0.3 s (measured at load 28, 2026-11-23): the lane's full instruction set, and each
/// problem judge-eval names on stderr when it fails (a PROMPT file it cannot read). The text it
/// could read still shows beside them.
pub fn judge_prompts(paths: &Paths, lane: &str) -> (String, Vec<String>) {
    let out = match run_judge_eval(paths, &["prompts", lane]) {
        Ok(out) => out,
        Err(e) => return (String::new(), vec![e]),
    };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return (text, vec![]);
    }
    let mut errors: Vec<String> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if errors.is_empty() {
        errors.push(format!(
            "{} prompts {lane} exited {}",
            paths.judge_eval, out.status
        ));
    }
    (text, errors)
}

/// Every part but judge-eval's, read fresh, with judge-eval's answer given.
pub fn files_with(paths: &Paths, judge_eval: Result<String, String>) -> Fleet {
    let at = jobs::now();
    let mut errors = vec![];
    let (confs, e) = read_confs(&paths.agents, &paths.jobs.agentctl);
    errors.extend(e.into_iter().map(|e| format!("workers: {e}")));
    let (runs, e) = jobs::agentctl_runs(&paths.jobs, at - WEEK);
    errors.extend(e.into_iter().map(|e| format!("workers: {e}")));
    let timers = jobs::timer_starts().unwrap_or_else(|e| {
        errors.push(format!("timers: {e}"));
        HashMap::new()
    });
    let activity: HashMap<String, Outcome> = confs
        .iter()
        .filter_map(|c| {
            let (text, _) = tail(&c.inbox.join("activity.log"), ACTIVITY_TAIL).ok()?;
            Some((c.name.clone(), text.lines().rev().find_map(parse_activity)?))
        })
        .collect();
    let held: HashMap<String, (i64, String)> = confs
        .iter()
        .filter_map(|c| Some((c.name.clone(), read_held(&c.inbox)?)))
        .collect();
    let roles = read_roles(&paths.roles, &confs);
    let lf = langfuse_sessions(&paths.agents.join("nightly-measure.conf"));
    let calls = match tail(&paths.calls, CALLS_TAIL) {
        Ok((text, _)) => calls(&text, &lf, at),
        Err(e) => {
            errors.push(format!("calls: {e}"));
            HashMap::new()
        }
    };
    let (judge, evals, scores) = match judge_eval.and_then(|t| judges(&t)) {
        Ok(x) => x,
        Err(e) => {
            errors.push(format!("judges: {e}"));
            Default::default()
        }
    };
    let regs: HashMap<String, Registry> = confs
        .iter()
        .map(|c| (c.name.clone(), registry(c, &roles, &calls, &evals)))
        .collect();
    // The file Costs' fleet figure reads, so a runner's dollars match there.
    let spent = crate::fleet_cost::load(&paths.fleet_cost)
        .inspect(|f| {
            if f.stale(at) {
                errors.push(format!(
                    "cost 24h: stale, the figures are {}h old",
                    (at - f.as_of_epoch) / 3600
                ));
            }
        })
        .map(|f| f.by_runner)
        .unwrap_or_else(|e| {
            errors.push(format!("cost 24h: {e}"));
            Default::default()
        });
    let mut workers = workers(confs, &runs, &activity, &timers, at);
    for w in &mut workers {
        if let Some(c) = spent.get(&w.name) {
            w.cost_24h = c.priced();
            w.cost_estimated = c.estimated >= 0.005;
        }
        // A runner no timer starts can name its own next try (inbox-triage's retry).
        w.next = w
            .next
            .or_else(|| runner::status_next(&paths.jobs.agentctl, &w.name));
        w.registry = regs.get(&w.name).cloned().unwrap_or_default();
        w.score = scores.get(&w.name).cloned();
        if let Some((since, why)) = held.get(&w.name) {
            w.held_since = Some(*since);
            w.held_why = why.clone();
        }
    }

    let sessions = match std::fs::read_to_string(&paths.state) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            errors.push(format!("sessions: {e}"));
            serde_json::Value::Null
        }),
        Err(e) => {
            errors.push(format!("sessions: {}: {e}", paths.state.display()));
            serde_json::Value::Null
        }
    };
    let who = who::build(&workers, &sessions, at);
    let unled = who::unled(&workers, &sessions);
    let mut legend = who::legend(&paths.lanes);
    legend.push(crate::fleet_cost::FLEET_LEGEND.into());
    let dispatch = read_dispatch(&paths.dispatch, at, &mut errors);
    Fleet {
        at,
        errors,
        workers,
        who,
        unled,
        legend,
        dispatch,
        judge,
    }
}

/// fleet-dispatch's verdicts and log.md counts, for the runner page.
fn read_dispatch(dir: &Path, at: i64, errors: &mut Vec<String>) -> Dispatch {
    let mut dispatch = match tail(&dir.join("verdicts.jsonl"), VERDICT_TAIL) {
        Ok((text, cut)) => verdicts(&text, cut, at),
        Err(e) => {
            errors.push(format!("dispatch: {e}"));
            Dispatch::default()
        }
    };
    match tail(&dir.join("log.md"), LOG_TAIL) {
        Ok((text, _)) => dispatch.log_24h = log_counts(&text, &local_minute(at - DAY)),
        Err(e) => errors.push(format!("dispatch log: {e}")),
    }
    dispatch
}

/// One runner's config: only what the tab shows.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Conf {
    pub name: String,
    pub lane: String,
    pub description: String,
    pub schedule: String,
    pub enabled: bool,
    pub inbox: PathBuf,
    pub kind: String,
    pub role: String,
    pub model: String,
    pub prompt: String,
    /// SCORE, the truth source judges.md scores the lane by; empty for an unscored runner.
    pub score: String,
    pub effect: String,
    /// A call's CALLER; empty on a runner.
    pub caller: String,
    pub detail: String,
    pub tier: u8,
    pub oversees: String,
}

impl Conf {
    /// A lane, as judges.md defines it and judge-eval's `prompt_lanes` lists it: a conf with a
    /// SCORE or a PROMPT.
    pub fn instructed(&self) -> bool {
        !self.score.is_empty() || !self.prompt.is_empty()
    }
}

/// A conf's (or a role's) `KEY=value` lines as agentctl sources them, in file order. Quotes are
/// stripped and `$HOME` expanded; nothing fancier is. A comment or a line whose left side is not
/// a shell name is skipped.
fn assignments(text: &str, home: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for l in text.lines() {
        let l = l.trim();
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
            .unwrap_or(v);
        out.push((
            k.to_string(),
            v.replace("${HOME}", home).replace("$HOME", home),
        ));
    }
    out
}

/// The `assignments` for the keys asked for; a later line wins, as in the shell.
fn kv(text: &str, keys: &[&str], home: &str) -> HashMap<String, String> {
    assignments(text, home)
        .into_iter()
        .filter(|(k, _)| keys.contains(&k.as_str()))
        .collect()
}

/// One runner's conf, for the keys the tab shows.
pub fn parse_conf(name: &str, text: &str, home: &str, state: &Path) -> Conf {
    let kv = kv(
        text,
        &[
            "LANE",
            "DESCRIPTION",
            "SCHEDULE",
            "ENABLED",
            "INBOX",
            "KIND",
            "ROLE",
            "MODEL",
            "PROMPT",
            "SCORE",
            "EFFECT",
            "CALLER",
            "DETAIL",
            "TIER",
            "OVERSEES",
        ],
        home,
    );
    let get = |k: &str| kv.get(k).cloned().unwrap_or_default();
    Conf {
        name: name.to_string(),
        lane: get("LANE"),
        description: get("DESCRIPTION"),
        schedule: get("SCHEDULE"),
        enabled: get("ENABLED") != "no",
        inbox: kv
            .get("INBOX")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| state.join(name)),
        kind: get("KIND"),
        role: get("ROLE"),
        model: get("MODEL"),
        prompt: get("PROMPT"),
        score: get("SCORE"),
        effect: get("EFFECT"),
        caller: get("CALLER"),
        detail: get("DETAIL"),
        tier: get("TIER").parse().unwrap_or(2),
        oversees: get("OVERSEES"),
    }
}

/// Each role the confs name: (ROLE_DESC, its capabilities in a few words). A role with no file
/// says so in place of its capabilities.
fn read_roles(dir: &Path, confs: &[Conf]) -> HashMap<String, (String, String)> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = HashMap::new();
    for c in confs.iter().filter(|c| !c.role.is_empty()) {
        if out.contains_key(&c.role) {
            continue;
        }
        let r = match std::fs::read_to_string(dir.join(format!("{}.role", c.role))) {
            Ok(t) => parse_role(&t, &home),
            Err(_) => (String::new(), "no role file".into()),
        };
        out.insert(c.role.clone(), r);
    }
    out
}

/// A role file's ROLE_DESC and its ROLE_WRITE, ROLE_TASK, ROLE_BASH and ROLE_MCP, which are
/// what the role takes away (`--disallowedTools`).
pub fn parse_role(text: &str, home: &str) -> (String, String) {
    let kv = kv(
        text,
        &[
            "ROLE_DESC",
            "ROLE_WRITE",
            "ROLE_TASK",
            "ROLE_BASH",
            "ROLE_MCP",
        ],
        home,
    );
    let get = |k: &str| kv.get(k).map_or("-", |v| v.as_str());
    let caps = format!(
        "write {}, task {}, bash {}, mcp {}",
        get("ROLE_WRITE"),
        get("ROLE_TASK"),
        get("ROLE_BASH"),
        get("ROLE_MCP")
    );
    (kv.get("ROLE_DESC").cloned().unwrap_or_default(), caps)
}

/// `agentctl list --md`'s trigger words for a conf.
fn trigger(c: &Conf) -> String {
    let t = match c.kind.as_str() {
        "call" => "called by its caller".to_string(),
        "persistent" => "always on".to_string(),
        _ if !c.schedule.is_empty() => c.schedule.clone(),
        _ => "started by another runner".to_string(),
    };
    if c.enabled {
        t
    } else {
        format!("{t} (disabled)")
    }
}

fn registry(
    c: &Conf,
    roles: &HashMap<String, (String, String)>,
    calls: &HashMap<String, Calls>,
    evals: &HashMap<String, Eval>,
) -> Registry {
    let (role_desc, caps) = roles.get(&c.role).cloned().unwrap_or_default();
    Registry {
        kind: c.kind.clone(),
        trigger: trigger(c),
        role: c.role.clone(),
        role_desc,
        caps,
        model: c.model.clone(),
        effect: c.effect.clone(),
        prompt: c.prompt.clone(),
        calls: calls.get(&c.name).cloned().unwrap_or_default(),
        eval: evals.get(&c.name).cloned(),
    }
}

/// `<SO_LF_URL>/project/<SO_LF_PROJECT>/sessions/` from nightly-measure.conf, as agent-ask's
/// trace builds it; empty when either is unset.
fn langfuse_sessions(conf: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let kv = kv(&text, &["SO_LF_URL", "SO_LF_PROJECT"], &home);
    match (kv.get("SO_LF_URL"), kv.get("SO_LF_PROJECT")) {
        (Some(u), Some(p)) if !u.is_empty() && !p.is_empty() => {
            format!("{}/project/{p}/sessions/", u.trim_end_matches('/'))
        }
        _ => String::new(),
    }
}

/// One calls.jsonl line: the agent that made it, the call, and its prompt's short sha. A line
/// that does not parse, or has no agent or time, is None.
pub(crate) fn parse_call(l: &str, lf: &str) -> Option<(String, Call, String)> {
    let v = serde_json::from_str::<serde_json::Value>(l).ok()?;
    let n = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let agent = s("agent");
    let at = ts(&s("at"))?;
    if agent.is_empty() {
        return None;
    }
    let sid = s("session_id");
    let call = Call {
        id: s("id"),
        at,
        ms: n("duration_ms"),
        ok: n("exit") == 0 && v.get("is_error").and_then(|x| x.as_bool()) != Some(true),
        model: Some(s("gen_ai.response.model"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| s("gen_ai.request.model")),
        cost: v.get("cost_usd").and_then(|x| x.as_f64()),
        tokens: n("gen_ai.usage.input_tokens")
            + n("gen_ai.usage.output_tokens")
            + n("cache_read_tokens")
            + n("cache_write_tokens"),
        link: if lf.is_empty() || sid.is_empty() {
            String::new()
        } else {
            format!("{lf}{sid}")
        },
    };
    Some((agent, call, s("prompt_sha").chars().take(7).collect()))
}

/// Each runner's calls from calls.jsonl: the day before `at` counted, and the newest
/// `RECENT_CALLS` in the tail listed. `lf` is the Langfuse sessions URL a call's session_id
/// joins; empty leaves the links empty.
pub fn calls(text: &str, lf: &str, at: i64) -> HashMap<String, Calls> {
    calls_of(text.lines().filter_map(|l| parse_call(l, lf)), at)
}

/// `calls` over lines already parsed by `parse_call`, in file order.
pub(crate) fn calls_of(
    rows: impl IntoIterator<Item = (String, Call, String)>,
    at: i64,
) -> HashMap<String, Calls> {
    let mut by: HashMap<String, (Calls, Vec<u64>)> = HashMap::new();
    for (agent, call, sha) in rows {
        let (c, durs) = by.entry(agent).or_default();
        if call.at >= at - DAY {
            c.n_24h += 1;
            c.errors_24h += u32::from(!call.ok);
            if let Some(x) = call.cost {
                *c.cost_24h.get_or_insert(0.0) += x;
            }
            c.tokens_24h += call.tokens;
            durs.push(call.ms);
        }
        // The file is in write order, so the last line seen is the newest.
        c.prompt_sha = sha;
        c.recent.push(call);
        if c.recent.len() > RECENT_CALLS {
            c.recent.remove(0);
        }
    }
    by.into_iter()
        .map(|(k, (mut c, mut durs))| {
            c.recent.reverse();
            durs.sort_unstable();
            // As judge-eval's p95.
            c.p95_ms = nearest_rank(&durs, 95);
            (k, c)
        })
        .collect()
}

pub(crate) fn read_confs(dir: &Path, state: &Path) -> (Vec<Conf>, Vec<String>) {
    let home = std::env::var("HOME").unwrap_or_default();
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => return (vec![], vec![format!("{}: {e}", dir.display())]),
    };
    let mut errors = vec![];
    let mut out = vec![];
    for p in rd.flatten().map(|e| e.path()) {
        let Some(name) = p
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".conf"))
        else {
            continue;
        };
        match std::fs::read_to_string(&p) {
            Ok(t) => out.push(parse_conf(name, &t, &home, state)),
            Err(e) => errors.push(format!("{}: {e}", p.display())),
        }
    }
    (out, errors)
}

/// One activity.log line, `[<iso time>] outcome=<WORD> <detail>` (agent-proof.sh).
pub fn parse_activity(line: &str) -> Option<Outcome> {
    let rest = line.strip_prefix('[')?;
    let (when, rest) = rest.split_once("] ")?;
    let rest = rest.strip_prefix("outcome=")?;
    let (word, text) = rest.split_once(' ').unwrap_or((rest, ""));
    Some(Outcome {
        word: word.to_string(),
        ok: word_ok(word),
        at: ts(when),
        text: text.trim().to_string(),
    })
}

/// agent-proof's verdicts: FAILED and STALLED fail, BLOCKED waits, the rest pass.
fn word_ok(word: &str) -> Option<bool> {
    match word {
        "FAILED" | "STALLED" => Some(false),
        "BLOCKED" => None,
        _ => Some(true),
    }
}

/// One row per configured runner, from its runs in the ledger (the week before `at`), its
/// newest activity line, and its timer. A ledger name with no conf is a retired runner and
/// gets no row. Exceptions first: a failure in 24h, then a run past its usual length; then
/// enabled runners, then by name.
pub fn workers(
    confs: Vec<Conf>,
    runs: &[Job],
    activity: &HashMap<String, Outcome>,
    timers: &HashMap<String, i64>,
    at: i64,
) -> Vec<Worker> {
    let mut out: Vec<Worker> = confs
        .into_iter()
        .map(|c| {
            let mine: Vec<&Job> = runs.iter().filter(|j| j.name == c.name).collect();
            let mut w = Worker {
                instructed: c.instructed(),
                next: timers
                    .get(&format!("{AGENTCTL_PREFIX}{}.service", c.name))
                    .copied()
                    .filter(|&n| n > 0),
                why: activity.get(&c.name).cloned(),
                called_by: Some(c.caller).filter(|v| !v.is_empty()),
                detail: c.detail,
                tier: c.tier,
                oversees: c.oversees,
                name: c.name,
                lane: c.lane,
                description: c.description,
                schedule: c.schedule,
                enabled: c.enabled,
                ..Default::default()
            };
            let mut newest: Option<&Job> = None;
            let mut lengths: Vec<i64> = vec![];
            for j in mine {
                if j.state == State::Running {
                    w.running_since = j.started.or(Some(at));
                    continue;
                }
                if j.finished.is_some_and(|f| f >= at - DAY) {
                    w.runs_24h += 1;
                    w.failed_24h += u32::from(j.ok == Some(false));
                }
                lengths.extend(j.secs);
                if newest.is_none_or(|n| j.finished > n.finished) {
                    newest = Some(j);
                }
            }
            w.usual_s = usual(lengths);
            w.overdue = w
                .running_since
                .is_some_and(|t| w.usual_s.is_some_and(|u| at - t > u.max(OVERDUE_FLOOR_S)));
            w.state = match (w.running_since, w.enabled) {
                (Some(_), _) => "running",
                (None, true) => "idle",
                (None, false) => "off",
            }
            .into();
            w.last = newest
                .map(|j| Outcome {
                    word: j.result.clone(),
                    ok: j.ok,
                    at: j.finished,
                    text: String::new(),
                })
                .or_else(|| {
                    w.why.clone().map(|o| Outcome {
                        text: String::new(),
                        ..o
                    })
                });
            w
        })
        .collect();
    let rank = |w: &Worker| match (w.failed_24h > 0, w.overdue) {
        (true, _) => 0,
        (false, true) => 1,
        (false, false) => 2,
    };
    out.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then(b.enabled.cmp(&a.enabled))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// A runner's standing hold from its state dir, None when it has no `held_since`.
fn read_held(dir: &Path) -> Option<(i64, String)> {
    let since = std::fs::read_to_string(dir.join("held_since")).ok()?;
    let why = std::fs::read_to_string(dir.join("held_why")).unwrap_or_default();
    Some((since.trim().parse().ok()?, why.trim().to_string()))
}

/// The 90th percentile of `lengths`, nearest rank; None under `USUAL_RUNS` of them.
fn usual(mut lengths: Vec<i64>) -> Option<i64> {
    if lengths.len() < USUAL_RUNS {
        return None;
    }
    lengths.sort_unstable();
    nearest_rank(&lengths, 90)
}

/// The nearest-rank `pct`th percentile of `sorted`, None when it is empty.
fn nearest_rank<T: Copy>(sorted: &[T], pct: usize) -> Option<T> {
    let rank = (sorted.len() * pct).div_ceil(100);
    sorted.get(rank.saturating_sub(1)).copied()
}

/// The verdicts tail: the newest first, and counts by verdict for the day and the week before
/// `at`. `cut` says the tail is not the whole file.
pub fn verdicts(text: &str, cut: bool, at: i64) -> Dispatch {
    let mut d = Dispatch::default();
    let mut oldest = i64::MAX;
    let mut all: Vec<Verdict> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Verdict>(l).ok())
        .filter_map(|mut v| {
            v.ts = ts(&v.at)?;
            Some(v)
        })
        .collect();
    for v in &all {
        oldest = oldest.min(v.ts);
        if v.ts >= at - WEEK {
            *d.counts_7d.entry(v.verdict.clone()).or_default() += 1;
        }
        if v.ts >= at - DAY {
            *d.counts_24h.entry(v.verdict.clone()).or_default() += 1;
        }
    }
    d.partial = cut && oldest >= at - WEEK;
    // The file is in write order; a stable sort keeps one pass's verdicts in that order.
    all.sort_by_key(|v| std::cmp::Reverse(v.ts));
    all.truncate(RECENT_VERDICTS);
    d.recent = all;
    d
}

/// log.md lines (`- YYYY-MM-DD HH:MM <verb> ...`, local time) at or after `since`, by verb.
/// The fixed-width stamp compares as text.
pub fn log_counts(text: &str, since: &str) -> BTreeMap<String, u32> {
    let mut out = BTreeMap::new();
    for l in text.lines() {
        let Some(rest) = l.strip_prefix("- ") else {
            continue;
        };
        if rest.len() < 17 || !rest.is_char_boundary(16) || &rest[..16] < since {
            continue;
        }
        if let Some(verb) = rest[16..].split_whitespace().next() {
            *out.entry(verb.to_string()).or_default() += 1;
        }
    }
    out
}

pub(crate) fn local_minute(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// judge-eval run on the confs this reader reads, so both see the same lanes.
fn run_judge_eval(paths: &Paths, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(&paths.judge_eval)
        .args(args)
        .env("AGENTCTL_CONF_DIR", &paths.agents)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", paths.judge_eval))
}

/// The answer judge's tiles, each lane's per-rule table and each lane's score, by agent name.
pub type Judges = (Judge, HashMap<String, Eval>, HashMap<String, RunnerScore>);

/// From one `judge-eval --all --json`, under each judge's current prompt: the answer judge's
/// tiles and each lane's per-rule table; under any prompt, each lane's 7d score. No count is made
/// here: judge-eval is the one scorer.
pub fn judges(json: &str) -> Result<Judges, String> {
    #[derive(Deserialize)]
    struct All {
        agents: Vec<Agent>,
    }
    #[derive(Deserialize)]
    struct Agent {
        agent: String,
        prompt_sha: String,
        total: Total,
        #[serde(default)]
        week: JudgeWeek,
        #[serde(default)]
        verdicts: Vec<AskVerdict>,
        #[serde(default)]
        cells: Vec<Cell>,
        #[serde(default)]
        live: Vec<String>,
        #[serde(default)]
        rules: Vec<Score>,
        #[serde(default)]
        score_7d: Option<RunnerScore>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Total {
        // precision is read through `score`: a field named here would hide it from the flatten.
        #[serde(flatten)]
        score: Score,
        tp: u32,
        fp: u32,
        deferred: u32,
        pending: u32,
        unscorable: u32,
        kappa: Option<f64>,
    }
    let all: All = serde_json::from_str(json).map_err(|e| format!("judge-eval: {e}"))?;
    let mut evals = HashMap::new();
    let mut scores = HashMap::new();
    let mut ask = None;
    for mut a in all.agents {
        if let Some(sc) = a.score_7d.take() {
            scores.insert(a.agent.clone(), sc);
        }
        evals.insert(
            a.agent.clone(),
            Eval {
                prompt_sha: a.prompt_sha.chars().take(7).collect(),
                live: a.live.clone(),
                total: a.total.score.clone(),
                rules: a.rules.clone(),
            },
        );
        if a.agent == "ask-judge" {
            ask = Some(a);
        }
    }
    let a = ask.ok_or("judge-eval: no ask-judge block")?;
    let t = a.total;
    let judge = Judge {
        agree: t.tp,
        disagree: t.fp,
        deferred: t.deferred,
        pending: t.pending,
        unscored: t.unscorable,
        precision: t.score.precision,
        kappa: t.kappa,
        prompt: a.prompt_sha.chars().take(7).collect(),
        week: a.week,
        verdicts: a.verdicts,
        cells: a.cells,
        table: None,
    };
    Ok((judge, evals, scores))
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
mod tests {
    use super::*;
    use crate::jobs::Source;

    const T: i64 = 1_762_200_000; // 2025-11-03T12:00:00-08:00

    fn conf(name: &str, enabled: bool) -> Conf {
        Conf {
            name: name.into(),
            enabled,
            ..Default::default()
        }
    }

    #[test]
    fn a_standing_hold_is_read_from_the_runner_dir_and_none_without_held_since() {
        let dir = std::env::temp_dir().join(format!("hub-fleet-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_held(&dir), None);
        std::fs::write(dir.join("held_since"), "1793992126\n").unwrap();
        std::fs::write(dir.join("held_why"), "at its budget cap").unwrap();
        assert_eq!(
            read_held(&dir),
            Some((1_793_992_126, "at its budget cap".to_string()))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn timestamps_with_and_without_a_colon_in_the_offset() {
        assert_eq!(ts("2026-11-02T15:17:08-08:00"), Some(1_793_661_428));
        assert_eq!(ts("2026-11-02T15:17:08-0800"), Some(1_793_661_428));
        assert_eq!(ts("yesterday"), None);
    }

    #[test]
    fn a_judge_block_links_to_the_runner_whose_conf_names_it() {
        let c = parse_conf(
            "dj",
            "DETAIL=dispatch-verdicts\n",
            "/home/k",
            Path::new("/st"),
        );
        assert_eq!(c.detail, "dispatch-verdicts");
        let w = |name: &str, detail: &str| Worker {
            name: name.into(),
            detail: detail.into(),
            ..Default::default()
        };
        let ws = [w("dream", ""), w("dispatch-judge", "dispatch-verdicts")];
        assert_eq!(page_for(&ws, "dispatch-verdicts"), Some("dispatch-judge"));
        assert_eq!(
            page_for(&ws, "ask-judge"),
            None,
            "no conf names it, no link"
        );
    }

    #[test]
    fn a_conf_reads_its_keys_and_defaults_the_rest() {
        let c = parse_conf(
            "brief",
            "# a comment\nNAME=brief\nLANE=observe\nDESCRIPTION='Morning briefing'\nSCHEDULE='*-*-* 06:45:00'\nINBOX=\"$HOME/.local/state/agentctl/brief\"\n",
            "/home/k",
            Path::new("/st"),
        );
        assert_eq!(c.lane, "observe");
        assert_eq!(c.description, "Morning briefing");
        assert_eq!(c.schedule, "*-*-* 06:45:00");
        assert!(c.enabled, "ENABLED defaults to yes");
        assert_eq!(
            c.inbox,
            PathBuf::from("/home/k/.local/state/agentctl/brief")
        );
        assert_eq!(c.detail, "", "no DETAIL= is no extras block");
        assert!(
            !c.instructed(),
            "no SCORE or PROMPT: judge-eval lists no such lane"
        );
        let lane = |text: &str| parse_conf("j", text, "/home/k", Path::new("/st"));
        assert!(lane("SCORE=ask-answers\n").instructed());
        let p = lane("PROMPT=\"$HOME/p.md\"\n");
        assert_eq!(p.prompt, "/home/k/p.md");
        let ws = workers(vec![p, c], &[], &HashMap::new(), &HashMap::new(), 0);
        let got: Vec<(&str, bool)> = ws.iter().map(|w| (w.name.as_str(), w.instructed)).collect();
        assert_eq!(
            got,
            [("brief", false), ("j", true)],
            "Log's Judges links a lane's page"
        );
        let off = parse_conf("x", "ENABLED=no\n", "/home/k", Path::new("/st"));
        assert!(!off.enabled);
        assert_eq!(
            off.inbox,
            PathBuf::from("/st/x"),
            "INBOX defaults to <state>/<name>"
        );
    }

    #[test]
    fn an_activity_line_parses() {
        let o = parse_activity(
            "[2026-11-03T19:48:08-08:00] outcome=NOOP interactive shepherd live (3m)",
        )
        .unwrap();
        assert_eq!(o.word, "NOOP");
        assert_eq!(o.ok, Some(true));
        assert_eq!(o.text, "interactive shepherd live (3m)");
        assert_eq!(o.at, ts("2026-11-03T19:48:08-08:00"));
        assert_eq!(
            parse_activity("[2026-11-03T19:48:08-08:00] outcome=BLOCKED")
                .unwrap()
                .ok,
            None
        );
        assert!(parse_activity("free text").is_none());
    }

    #[test]
    fn the_ledger_aggregates_per_runner() {
        let line = |name: &str, fin: i64, result: &str, outcome: &str| {
            format!(
                r#"{{"name":"{name}","invocation":"abc","started":{},"finished":{fin},"result":"{result}","exit":"1","outcome":"{outcome}","out":[0,1],"err":[0,1]}}"#,
                fin - 30
            )
        };
        let ledger = [
            line("dream", T - 3 * DAY, "success", "WORKED"),
            line("dream", T - 3600, "success", "NOOP"),
            line("dream", T - 600, "exit-code", ""),
            line("sentinel", T - 2 * DAY, "success", "WORKED"),
            line("sentinel", T - 120, "success", "STALLED"),
            line("retired", T - 60, "success", "WORKED"),
        ]
        .join("\n");
        let (mut runs, bad) = jobs::parse_agentctl_ledger(&ledger, T - WEEK);
        assert_eq!(bad, 0);
        let mut live = Job::new(jobs::Source::Agentctl, "sentinel", State::Running);
        live.started = Some(T - 5);
        runs.push(live);
        let activity = HashMap::from([(
            "idle".to_string(),
            parse_activity("[2026-11-03T10:00:00-08:00] outcome=NOOP nothing to do").unwrap(),
        )]);
        let timers = HashMap::from([("agentctl@dream.service".to_string(), T + 900)]);
        let w = workers(
            vec![
                conf("sentinel", true),
                conf("off", false),
                conf("dream", true),
                conf("idle", true),
            ],
            &runs,
            &activity,
            &timers,
            T,
        );
        let names: Vec<_> = w.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(
            names,
            ["dream", "sentinel", "idle", "off"],
            "no row for a retired runner; a failure in 24h comes first"
        );

        let dream = &w[0];
        assert_eq!(
            (dream.runs_24h, dream.failed_24h),
            (2, 1),
            "the 3-day-old run is out of the day"
        );
        let last = dream.last.as_ref().unwrap();
        assert_eq!(
            (last.word.as_str(), last.ok, last.at),
            ("exit-code exit=1", Some(false), Some(T - 600))
        );
        assert_eq!(dream.next, Some(T + 900));
        assert_eq!(dream.running_since, None);

        let s = &w[1];
        assert_eq!((s.runs_24h, s.failed_24h), (1, 1), "STALLED is a failure");
        assert_eq!(s.running_since, Some(T - 5));
        assert_eq!(s.last.as_ref().unwrap().word, "STALLED");

        let idle = &w[2];
        assert_eq!(idle.runs_24h, 0);
        assert_eq!(
            idle.last.as_ref().unwrap().word,
            "NOOP",
            "no run in the week: its activity line"
        );
        assert_eq!(idle.why.as_ref().unwrap().text, "nothing to do");
        assert!(w[3].last.is_none() && w[3].next.is_none());
    }

    #[test]
    fn verdicts_count_by_window() {
        let v = |verdict: &str, at: &str| {
            format!(
                r#"{{"project":"p","key":"k {at}","tier":3,"clear":true,"verdict":"{verdict}","reason":"r","at":"{at}"}}"#
            )
        };
        let text = [
            v("skip", "2025-10-20T12:00:00-08:00"),
            v("dispatch", "2025-10-30T12:00:00-08:00"),
            v("skip", "2025-11-03T01:00:00-08:00"),
            v("failed", "2025-11-03T11:00:00-08:00"),
            "not json".to_string(),
            r#"{"project":"p","key":"k","verdict":"skip","tier":null,"clear":null,"at":"2025-11-03T11:30:00-08:00"}"#.to_string(),
        ]
        .join("\n");
        let d = verdicts(&text, false, T);
        assert_eq!(
            d.counts_24h,
            BTreeMap::from([("failed".into(), 1), ("skip".into(), 2)])
        );
        assert_eq!(
            d.counts_7d,
            BTreeMap::from([
                ("dispatch".into(), 1),
                ("failed".into(), 1),
                ("skip".into(), 2)
            ])
        );
        assert!(!d.partial);
        assert_eq!(d.recent.len(), 5);
        assert_eq!(
            d.recent[0].tier, None,
            "newest first; a null tier stays null"
        );
        assert_eq!(d.recent[1].verdict, "failed");
        assert!(
            !verdicts(&text, true, T).partial,
            "the cut tail still reaches past the week"
        );
        assert!(
            verdicts(
                &text.lines().skip(2).collect::<Vec<_>>().join("\n"),
                true,
                T
            )
            .partial
        );
    }

    #[test]
    fn log_lines_count_by_verb_since_a_minute() {
        let text = "# fleet-dispatch\n- 2026-11-02 10:39 started a\n- 2026-11-03 09:00 started b\n- 2026-11-03 09:00 reaped c: gone\n- 2026-11-03 16:09 filled 3 rows\nfree text\n";
        assert_eq!(
            log_counts(text, "2026-11-03 09:00"),
            BTreeMap::from([
                ("filled".into(), 1),
                ("reaped".into(), 1),
                ("started".into(), 1)
            ])
        );
    }

    #[test]
    fn the_answer_judge_tiles_are_judge_evals_numbers() {
        let json = r#"{"at":1,"agents":[
          {"agent":"ask-judge","prompt_sha":"60c840b1234","total":{"verdicts":9,"tp":2,"fp":1,"fn":3,"tn":1,
            "deferred":4,"pending":1,"unscorable":2,"precision":66.7,"kappa":0.12},
           "week":{"live_pct":25.0,"coverage":40.0,"precision":90.0},
           "verdicts":[{"id":"Ab1","project":"p","question":"q?","judge":"yes","reason":"because",
             "you":"no","rule":"r","type":"ship_deploy","said":"would answer","score":"wrong","at":1700000000},
             {"id":"Ab2","said":"passed","score":"needless","at":null}],
           "cells":[{"type":"ship_deploy","level":"repo","verdicts":3,"errors":0,"tp":2,"fp":1,"scored":3,"pending":0,
             "precision":66.7,"precision_lo":20.8,"precision_hi":93.9,"live":true,"audited":3,"level_raised_pct":33.3},
             {"type":"","level":"","verdicts":1,"scored":0,"pending":1,"precision":null,"precision_lo":null,
              "precision_hi":null,"live":false,"audited":0,"level_raised_pct":0}]}]}"#;
        let (j, evals, _) = judges(json).unwrap();
        assert_eq!(evals["ask-judge"].prompt_sha, "60c840b");
        assert_eq!(
            (j.agree, j.disagree, j.deferred, j.pending, j.unscored),
            (2, 1, 4, 1, 2)
        );
        assert_eq!((j.precision, j.kappa), (Some(66.7), Some(0.12)));
        assert_eq!(j.prompt, "60c840b");
        assert_eq!(j.week.live_pct, Some(25.0));
        let v = &j.verdicts[0];
        assert_eq!(
            (v.kind.as_str(), v.you.as_str(), v.at),
            ("ship_deploy", "no", Some(1_700_000_000))
        );
        // Each cell is judge-eval's, untouched: nothing here recounts it.
        let c = &j.cells[0];
        assert_eq!(
            (
                c.kind.as_str(),
                c.level.as_str(),
                c.verdicts,
                c.scored,
                c.audited,
                c.live
            ),
            ("ship_deploy", "repo", 3, 3, 3, true)
        );
        assert_eq!(
            (
                c.precision,
                c.precision_lo,
                c.precision_hi,
                c.level_raised_pct
            ),
            (Some(66.7), Some(20.8), Some(93.9), Some(33.3))
        );
        assert_eq!((j.cells[1].precision, j.cells[1].pending), (None, 1));
        for (filter, want) in [
            ("all", 2),
            ("would answer", 1),
            ("passed", 1),
            ("answered", 0),
            ("wrong", 1),
        ] {
            assert_eq!(
                j.verdicts.iter().filter(|v| v.shown(filter)).count(),
                want,
                "{filter}"
            );
        }
    }

    #[test]
    fn the_verdict_tiles_count_every_verdict_past_the_page() {
        let v = |said: &str, score: &str, question: &str| AskVerdict {
            said: said.into(),
            score: score.into(),
            question: question.into(),
            ..Default::default()
        };
        let mut j = Judge {
            verdicts: (0..55)
                .map(|_| v("would answer", "wrong", "ship it?"))
                .collect(),
            ..Default::default()
        };
        j.verdicts
            .extend((0..5).map(|_| v("passed", "-", "deploy now?")));
        let mut cut = j.clone();
        cut.view(&View::new::<AskVerdict>("", "wrong", "", ""), 6, 10);
        assert_eq!(cut.verdicts.len(), 5, "page 6 holds the last 5 of 55");
        let t = cut.table.as_ref().unwrap();
        assert_eq!((t.total, t.shown), (60, 55));
        assert_eq!(t.pager.map(|p| (p.page, p.pages)), Some((6, 6)));
        let n = |name: &str| t.states.iter().find(|c| c.name == name).unwrap();
        assert_eq!(
            [
                ASK_FILTERS[0],
                ASK_FILTERS[2],
                ASK_FILTERS[3],
                ASK_FILTERS[4]
            ]
            .map(|f| n(f).n),
            [60, 55, 5, 55]
        );
        assert_eq!(n("wrong").tone, Some(crate::vocab::Level::Bad));
        assert_eq!(n("answered").n, 0);
        // a word searches the question
        j.view(&View::new::<AskVerdict>("deploy", "", "", ""), 1, 10);
        assert_eq!(j.verdicts.len(), 5);
        assert!(j.table.unwrap().pager.is_none(), "one page is not paged");
    }

    #[test]
    fn each_lanes_score_cell_and_title_are_judge_evals_score_7d_as_written() {
        let json = r#"{"agents":[
          {"agent":"ask-judge","prompt_sha":"a","score":"ask-answers",
           "total":{"verdicts":1,"tp":0,"fp":0,"fn":0,"tn":0},
           "score_7d":{"window":"7d","right":7,"n":9,"pending":4,"value":null,"text":"n<30",
             "title":"7d, 7 of 9 right, 4 pending, ask-answers; a percent at 30 rows"}},
          {"agent":"inbox-triage","prompt_sha":"b","score":"triage-untouched",
           "total":{"verdicts":44,"tp":41,"fp":3},
           "score_7d":{"window":"7d","right":41,"n":44,"pending":3,"value":93.2,"text":"93% untouched",
             "title":"7d, 41 of 44 right, 3 pending, triage-untouched"}},
          {"agent":"ask-sweep","prompt_sha":"","score":"unrecorded","total":{},
           "score_7d":{"window":"7d","right":0,"n":0,"pending":0,"value":null,"text":"-",
             "title":"unrecorded: no counted outcome"}},
          {"agent":"old-lane","prompt_sha":"c","total":{}}]}"#;
        let (_, _, scores) = judges(json).unwrap();
        let cell = |a: &str| {
            let s = &scores[a];
            (s.text.as_str(), s.title.as_str())
        };
        assert_eq!(
            cell("inbox-triage"),
            (
                "93% untouched",
                "7d, 41 of 44 right, 3 pending, triage-untouched"
            )
        );
        assert_eq!(
            cell("ask-judge"),
            (
                "n<30",
                "7d, 7 of 9 right, 4 pending, ask-answers; a percent at 30 rows"
            )
        );
        assert_eq!(cell("ask-sweep"), ("-", "unrecorded: no counted outcome"));
        // A judge-eval with no score_7d for a lane gives it no score: the surfaces draw "-".
        assert!(!scores.contains_key("old-lane"));
    }

    #[test]
    fn a_judge_eval_answer_with_no_ask_judge_block_is_an_error_not_zeros() {
        assert!(judges(r#"{"agents":[]}"#).is_err());
        assert!(judges("not json").is_err());
    }

    #[test]
    fn each_judge_gets_its_per_rule_table_from_the_one_judge_eval_read() {
        let json = r#"{"agents":[
          {"agent":"ask-judge","prompt_sha":"aaaaaaaaa","total":{"verdicts":40,"tp":6,"fp":0,"fn":0,"tn":0},
           "live":["ship_deploy"],
           "rules":[{"rule":"ship_deploy","verdicts":9,"errors":0,"scored":6,"precision":100.0,
                     "false_defer_pct":null,"live":true},
                    {"rule":"taste","verdicts":31,"scored":28,"precision":null,"false_defer_pct":18.0,
                     "live":false}],
           "misses":[]},
          {"agent":"dispatch-judge","prompt_sha":"bbbbbbbbb","total":{"verdicts":16,"errors":2,"tp":0,"fp":0,"fn":0,"tn":0}}]}"#;
        let (_, evals, _) = judges(json).unwrap();
        let a = &evals["ask-judge"];
        assert_eq!(a.live, vec!["ship_deploy".to_string()]);
        assert_eq!(a.total.verdicts, 40);
        assert_eq!(
            (
                a.rules[0].rule.as_str(),
                a.rules[0].scored,
                a.rules[0].precision,
                a.rules[0].live
            ),
            ("ship_deploy", 6, Some(100.0), true)
        );
        assert_eq!(
            (a.rules[1].false_defer_pct, a.rules[1].live),
            (Some(18.0), false)
        );
        let d = &evals["dispatch-judge"];
        assert_eq!(
            (d.prompt_sha.as_str(), d.total.errors, d.rules.len()),
            ("bbbbbbb", 2, 0)
        );
    }

    #[test]
    fn a_conf_names_its_registry_and_its_role_names_what_it_takes_away() {
        let c = parse_conf(
            "ask-judge",
            "KIND=call\nROLE=observe\nMODEL=sonnet-5-5\nPROMPT=\"$HOME/p/policy.md\"\nEFFECT='writes a verdict'\n",
            "/home/k",
            Path::new("/st"),
        );
        assert_eq!(
            (
                c.kind.as_str(),
                c.role.as_str(),
                c.model.as_str(),
                c.prompt.as_str(),
                c.effect.as_str()
            ),
            (
                "call",
                "observe",
                "sonnet-5-5",
                "/home/k/p/policy.md",
                "writes a verdict"
            )
        );
        assert_eq!(trigger(&c), "called by its caller");
        let sched = Conf {
            schedule: "daily".into(),
            enabled: false,
            ..c.clone()
        };
        assert_eq!(
            trigger(&Conf {
                kind: "oneshot".into(),
                ..sched.clone()
            }),
            "daily (disabled)"
        );
        assert_eq!(
            trigger(&Conf {
                kind: "oneshot".into(),
                schedule: String::new(),
                enabled: true,
                ..c
            }),
            "started by another runner"
        );
        let (desc, caps) = parse_role(
            "ROLE_DESC=\"read only\"\nROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=yes\nROLE_MCP=none\n",
            "/home/k",
        );
        assert_eq!(desc, "read only");
        assert_eq!(caps, "write no, task no, bash yes, mcp none");
    }

    #[test]
    fn calls_count_the_day_and_list_the_newest_with_a_langfuse_link() {
        let line = |at: &str, exit: u8, err: bool, ms: u64, sid: &str| {
            format!(
                r#"{{"id":"c{ms}","agent":"ask-judge","at":"{at}","duration_ms":{ms},"exit":{exit},"is_error":{err},"gen_ai.request.model":"sonnet","gen_ai.response.model":"claude-sonnet-5-5","prompt_sha":"3fa1c2deadbeef","session_id":"{sid}","gen_ai.usage.input_tokens":10,"gen_ai.usage.output_tokens":5,"cache_read_tokens":100,"cache_write_tokens":1,"cost_usd":0.01}}"#
            )
        };
        // T is 2025-11-03T20:00:00Z; the first call is two days old.
        let text = [
            line("2025-11-01T12:00:00Z", 0, false, 100, "s0"),
            line("2025-11-03T10:00:00Z", 0, false, 200, "s1"),
            line("2025-11-03T11:00:00Z", 1, false, 300, ""),
            line("2025-11-03T12:00:00Z", 0, true, 400, "s3"),
            "not json".into(),
            line("2025-11-03T13:00:00Z", 0, false, 500, "s4"),
        ]
        .join("\n");
        let c = &calls(&text, "https://lf/project/P/sessions/", T)["ask-judge"];
        assert_eq!((c.n_24h, c.errors_24h, c.tokens_24h), (4, 2, 4 * 116));
        assert!((c.cost_24h.unwrap() - 0.04).abs() < 1e-9);
        assert_eq!(c.p95_ms, Some(500));
        assert_eq!(c.prompt_sha, "3fa1c2d");
        assert_eq!(c.recent.len(), RECENT_CALLS);
        assert_eq!(c.recent[0].id, "c500", "newest first");
        assert_eq!(c.recent[0].link, "https://lf/project/P/sessions/s4");
        assert_eq!(c.recent[0].model, "claude-sonnet-5-5");
        assert_eq!(
            (c.recent[1].ok, c.recent[2].ok, c.recent[2].link.as_str()),
            (false, false, "")
        );
        assert!(calls(&text, "", T)["ask-judge"].recent[0].link.is_empty());
    }

    #[test]
    fn a_tail_starts_at_a_whole_line() {
        let dir = std::env::temp_dir().join(format!("hub-fleet-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("log");
        std::fs::write(&p, "first line\nsecond\nthird\n").unwrap();
        assert_eq!(tail(&p, 10).unwrap(), ("third\n".to_string(), true));
        assert!(!tail(&p, 1000).unwrap().1);
        assert_eq!(tail(&dir.join("none"), 10).unwrap(), (String::new(), false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn run(name: &str, start: i64, secs: i64, ok: bool) -> Job {
        let mut j = Job::new(Source::Agentctl, name, State::Done);
        j.ok = Some(ok);
        j.started = Some(start);
        j.finished = Some(start + secs);
        j.secs = Some(secs);
        j
    }

    fn running(name: &str, start: i64) -> Job {
        let mut j = Job::new(Source::Agentctl, name, State::Running);
        j.started = Some(start);
        j
    }

    fn read(confs: Vec<Conf>, runs: &[Job], at: i64) -> Vec<Worker> {
        workers(confs, runs, &HashMap::new(), &HashMap::new(), at)
    }

    #[test]
    fn exceptions_come_first_failed_then_past_their_usual_length() {
        let at = 1_000_000;
        let usual = |n: &'static str| (1..=4).map(move |i| run(n, at - i * 1000, 100, true));
        let mut runs: Vec<Job> = usual("late").chain(usual("on-time")).collect();
        runs.push(running("late", at - 500));
        runs.push(running("on-time", at - 90));
        runs.push(run("bad", at - 2000, 100, false));
        let ws = read(
            ["a-quiet", "bad", "late", "on-time", "z-quiet"]
                .map(|n| conf(n, n != "a-quiet"))
                .to_vec(),
            &runs,
            at,
        );
        let order: Vec<&str> = ws.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(order, ["bad", "late", "on-time", "z-quiet", "a-quiet"]);
        assert!(ws[1].overdue, "500s against a usual 100s");
        assert!(!ws[2].overdue, "90s against a usual 100s is on time");
        assert_eq!(ws[1].usual_s, Some(100));
        assert_eq!(
            ws.iter().map(|w| w.state.as_str()).collect::<Vec<_>>(),
            ["idle", "running", "running", "idle", "off"]
        );
    }

    #[test]
    fn a_usual_length_needs_three_runs_and_short_ones_are_never_overdue() {
        let at = 1_000_000;
        // Two runs say nothing, however long this one has gone on.
        let mut runs = vec![
            run("few", at - 9000, 10, true),
            run("few", at - 8000, 10, true),
        ];
        runs.push(running("few", at - 5000));
        // Twice its usual 5s, and still under the floor.
        runs.extend((1..=4).map(|i| run("quick", at - i * 1000, 5, true)));
        runs.push(running("quick", at - 10));
        let ws = read(vec![conf("few", true), conf("quick", true)], &runs, at);
        assert_eq!(ws[0].usual_s, None);
        assert!(!ws[0].overdue);
        assert_eq!(ws[1].usual_s, Some(5));
        assert!(!ws[1].overdue);
    }

    #[test]
    fn the_usual_length_is_the_ninetieth_percentile() {
        assert_eq!(usual(vec![1, 2]), None);
        assert_eq!(usual(vec![3, 1, 2]), Some(3));
        assert_eq!(usual((1..=10).collect()), Some(9));
        assert_eq!(usual((1..=20).collect()), Some(18));
    }

    #[test]
    fn a_conf_reads_its_tier_and_what_it_oversees() {
        let c = parse_conf(
            "shepherd",
            "TIER=1\nOVERSEES=sessions\n",
            "/h",
            Path::new("/st"),
        );
        assert_eq!((c.tier, c.oversees.as_str()), (1, "sessions"));
        let c = parse_conf("dream", "KIND=oneshot\n", "/h", Path::new("/st"));
        assert_eq!((c.tier, c.oversees.as_str()), (2, ""));
    }

    #[test]
    fn a_conf_reads_its_caller() {
        let c = parse_conf(
            "ask-sweep",
            "KIND=call\nCALLER=dream\n",
            "/h",
            Path::new("/st"),
        );
        assert_eq!(c.caller, "dream");
        let w = workers(
            vec![c, conf("dream", true)],
            &[],
            &HashMap::new(),
            &HashMap::new(),
            T,
        );
        let by = |n: &str| w.iter().find(|w| w.name == n).unwrap().called_by.clone();
        assert_eq!(by("ask-sweep").as_deref(), Some("dream"));
        assert_eq!(by("dream"), None, "a runner has no caller");
    }
}
