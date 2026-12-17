//! The agentctl runners, read once for both surfaces (Sessions' Runners inner tab on agent-web and
//! the hub TUI, and Log's Judges): who is working, what each runner did, and how the two judges
//! call it. What it costs (the
//! accounts, where the tokens go) is `crate::costs`. Nothing here keeps a
//! copy; each part reads the file or series its writer owns:
//!
//! | part         | source                                                                   |
//! |--------------|--------------------------------------------------------------------------|
//! | workers      | `~/.config/agentctl/agents/*.conf`, agentctl's `runs.jsonl`, each runner's `<INBOX>/activity.log` and standing hold `held_since`/`held_why` (agent-proof), and the user timers (else the runner's own status `next=`); what each runner spent is `crate::costs` |
//! | who          | the workers with no timer and the leads, one row each, tiered (a scheduled runner is a Schedules row); a lead counts the `state.json` live sessions it oversees (`who::build`) |
//! | legend       | `~/.config/agentctl/lanes.tsv`, each row kind (lead, a lane) to what it means (`who::legend`) |
//! | registry     | each conf's KIND, ROLE, MODEL, PROMPT and EFFECT, its role's `roles/<role>.role`, the tail of agentctl-run's `calls.jsonl`, and nightly-measure.conf's Langfuse project for the call links |
//! | dispatch     | the tail of fleet-dispatch's `verdicts.jsonl`, and its day on the chain record (`ingest.jsonl`) |
//! | judges       | `judge-eval --all --json`, the one scorer (`~/.local/src/docs/judges.md`): the answer judge's tiles and each judge's per-rule table |
//!
//! One runner's page (`#sessions/runners/<name>`, read only when opened) is `runner::read`.
//!
//! Every part is a file read, fresh each time (judge-eval takes seconds, so agent-web keeps the read).

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};

use agent_core::conf::{assignments, kv, langfuse_sessions};

use crate::costs::DAY;
use crate::display::{read, Shown};
use crate::jobs::systemd::AGENTCTL_PREFIX;
use crate::jobs::{self, Job, State};
use crate::table::{Row, Summary, Val, View};

mod lists;
pub mod runner;
pub mod who;

const WEEK: i64 = 7 * DAY;
/// Verdicts listed, newest first.
const RECENT_VERDICTS: usize = 30;
/// How much of the end of each append-only log is read. verdicts.jsonl grows about 400 bytes a
/// verdict, so 1 MiB is several weeks; a tail that still starts inside the week says so.
const VERDICT_TAIL: u64 = 1 << 20;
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

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Worker {
    /// The runner's conf name, which its page is keyed by.
    #[serde(rename = "name")]
    pub runner: String,
    pub lane: String,
    pub description: Shown,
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
    pub held_why: Shown,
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
    #[serde(rename = "detail")]
    pub extras_block: String,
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
        .find(|w| w.extras_block == detail)
        .map(|w| w.runner.as_str())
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
    #[serde(deserialize_with = "read::chip")]
    pub text: Shown,
    /// "7d, 41 of 44 right, 3 pending, triage-untouched".
    #[serde(deserialize_with = "crate::display::read::note")]
    pub title: crate::display::Shown,
}

/// One runner as its conf defines it (`~/.config/agentctl/README.md`, "What an agent is"), and
/// its model calls from agentctl-run's ledger.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Registry {
    /// call, oneshot or persistent.
    pub kind: String,
    /// The words `agentctl list --md` uses: its schedule, "called by its caller", ...
    pub trigger: Shown,
    pub role: String,
    /// The role's ROLE_DESC and its capabilities ("write no, task no, bash no, mcp none").
    pub role_desc: Shown,
    pub caps: Shown,
    /// MODEL as pinned; empty when the conf pins none.
    pub model: String,
    /// EFFECT: acts, draft or none.
    #[serde(rename = "effect")]
    pub effect_mode: String,
    /// PROMPT, the git-tracked prompt file; empty for a runner whose prompt is in its script.
    #[serde(rename = "prompt")]
    pub prompt_path: String,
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
    /// The rules judge-eval runs live for the lane.
    #[serde(default, rename = "live")]
    pub live_rules: Vec<String>,
    pub total: Score,
    #[serde(default)]
    pub rules: Vec<Score>,
}

/// judge-eval's numbers for one rule (or the lane's total), as it gives them.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Score {
    #[serde(default, rename = "rule")]
    pub judge_rule: String,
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
    #[serde(rename = "word")]
    pub verdict: String,
    /// false failed, true passed, None neither (BLOCKED).
    pub ok: Option<bool>,
    pub at: Option<i64>,
    #[serde(skip_serializing_if = "Shown::is_empty")]
    pub text: Shown,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Verdict {
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default, deserialize_with = "read::note")]
    pub reason: Shown,
    /// `agent` or `human`: whose board lane the row sat in, so a held human-lane skip reads as one.
    #[serde(default)]
    pub lane: String,
    pub tier: Option<f64>,
    pub clear: Option<bool>,
    /// RFC 3339 as written; `ts` is it in unix seconds.
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub ts: i64,
}

/// The dispatch judge's verdict list is a table on the shared table (docs/dashboards.md rule 7):
/// the chips are the verdict words dispatch writes, and `when` sorts on the verdict's time.
impl Row for Verdict {
    const COLUMNS: &'static [&'static str] = &[
        "when", "project", "lane", "row", "verdict", "tier", "defined", "reason",
    ];
    const STATES: &'static [&'static str] = &["all", "dispatch", "skip", "failed", "error"];
    const FACETS: &'static [&'static str] = &["project", "lane", "verdict"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "row";
    const GLANCE: &'static [&'static str] = &["when", "verdict", "reason"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("dispatch", "the row was started"),
        ("skip", "the row was left for a later pass"),
        ("failed", "the judge's call failed"),
    ];
    const TONES: &'static [(&'static str, crate::vocab::Level)] = &[
        ("dispatch", crate::vocab::Level::Ok),
        ("skip", crate::vocab::Level::Neutral),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => Val::Num(self.ts as f64),
            "project" => Val::word(&self.project),
            "lane" => Val::word(&self.lane),
            "row" => Val::word(&self.key),
            "verdict" => Val::word(&self.verdict),
            "tier" => self.tier.into(),
            "defined" => self
                .clear
                .map_or(Val::None, |c| Val::word(if c { "yes" } else { "no" })),
            "reason" => Val::word(self.reason.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.verdict == state
    }
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Dispatch {
    pub recent: Vec<Verdict>,
    /// The verdict list's table controls, counted over every verdict: set by [`Dispatch::view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
    pub counts_24h: BTreeMap<String, u32>,
    pub counts_7d: BTreeMap<String, u32>,
    /// The read tail starts inside the week, so `counts_7d` is a floor.
    pub partial: bool,
    /// Dispatch's events on the chain record in the last day, by verb: started, reaped, filled, settled
    /// (`dispatch_counts`).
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
    #[serde(rename = "prompt")]
    pub prompt_sha: String,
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

impl Dispatch {
    /// Page `page` of `per` of the verdicts `view` keeps, with the summary over all of them.
    pub fn view(&mut self, view: &View, page: usize, per: usize) {
        let all = std::mem::take(&mut self.recent);
        let (mut shown, mut table) = view.summary(&all);
        crate::table::page(&mut shown, &mut table, page, per);
        self.recent = shown.into_iter().cloned().collect();
        self.table = Some(table);
    }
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
    #[serde(deserialize_with = "read::note")]
    pub question: Shown,
    /// The class of the question, on verdicts that record one.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "rule")]
    pub judge_rule: String,
    /// answered, would answer, passed or error.
    #[serde(rename = "said")]
    pub state: String,
    /// The option it answered or would answer.
    #[serde(deserialize_with = "read::note")]
    pub judge: Shown,
    #[serde(deserialize_with = "read::note")]
    pub reason: Shown,
    /// The quote from the ask behind the call.
    #[serde(deserialize_with = "read::note")]
    pub evidence: Shown,
    /// What the human did: their answer, kept, or pending.
    #[serde(deserialize_with = "read::note")]
    pub you: Shown,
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
            said => self.state == said,
        }
    }

    /// The Type cell: the ask's kind, else the rule the judge read it under.
    pub fn ask_type(&self) -> &str {
        if self.kind.is_empty() {
            &self.judge_rule
        } else {
            &self.kind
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
            "type" => text(self.ask_type()),
            "said" => text(&self.state),
            "question" => text(self.question.full()),
            "why" => Val::Text(
                [
                    self.judge_rule.as_str(),
                    self.evidence.full(),
                    self.reason.full(),
                ]
                .join(" "),
            ),
            "you" => text(self.you.full()),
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
    let activity: HashMap<String, Outcome> = confs.iter().filter_map(last_activity).collect();
    let held: HashMap<String, (i64, String)> = confs
        .iter()
        .filter_map(|c| Some((c.runner.clone(), read_held(&c.inbox)?)))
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
        .map(|c| (c.runner.clone(), registry(c, &roles, &calls, &evals)))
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
        if let Some(c) = spent.get(&w.runner) {
            w.cost_24h = c.priced();
            w.cost_estimated = c.estimated >= 0.005;
        }
        // A runner no timer starts can name its own next try (inbox-triage's retry).
        w.next = w
            .next
            .or_else(|| runner::status_next(&paths.jobs.agentctl, &w.runner));
        w.registry = regs.get(&w.runner).cloned().unwrap_or_default();
        w.score = scores.get(&w.runner).cloned();
        if let Some((since, why)) = held.get(&w.runner) {
            w.held_since = Some(*since);
            w.held_why = Shown::note(why);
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

/// A runner's newest outcome in its inbox's activity.log, keyed by the runner.
fn last_activity(c: &Conf) -> Option<(String, Outcome)> {
    let (text, _) = tail(&c.inbox.join("activity.log"), ACTIVITY_TAIL).ok()?;
    Some((
        c.runner.clone(),
        text.lines().rev().find_map(parse_activity)?,
    ))
}

/// fleet-dispatch's verdicts and its day on the chain record, for the runner page.
pub(crate) fn read_dispatch(paths: &Paths, at: i64, errors: &mut Vec<String>) -> Dispatch {
    let mut dispatch = match tail(&paths.dispatch.join("verdicts.jsonl"), VERDICT_TAIL) {
        Ok((text, cut)) => verdicts(&text, cut, at),
        Err(e) => {
            errors.push(format!("dispatch: {e}"));
            Dispatch::default()
        }
    };
    match record_day(&paths.notes_state, at - DAY) {
        Ok(text) => dispatch.log_24h = dispatch_counts(&text, at - DAY),
        Err(e) => errors.push(format!("chain record: {e}")),
    }
    dispatch
}

/// One runner's config: only what the tab shows.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Conf {
    pub runner: String,
    pub lane: String,
    pub description: Shown,
    pub schedule: String,
    pub enabled: bool,
    pub inbox: PathBuf,
    pub kind: String,
    pub role: String,
    pub model: String,
    pub prompt_path: String,
    /// SCORE, the truth source judges.md scores the lane by; empty for an unscored runner.
    pub score: String,
    pub effect_mode: String,
    /// A call's CALLER; empty on a runner.
    pub caller: String,
    pub extras_block: String,
    pub tier: u8,
    pub oversees: String,
}

impl Conf {
    /// A lane, as judges.md defines it and judge-eval's `prompt_lanes` lists it: a conf with a
    /// SCORE or a PROMPT.
    pub fn instructed(&self) -> bool {
        !self.score.is_empty() || !self.prompt_path.is_empty()
    }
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
        runner: name.to_string(),
        lane: get("LANE"),
        description: Shown::note(&get("DESCRIPTION")),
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
        prompt_path: get("PROMPT"),
        score: get("SCORE"),
        effect_mode: get("EFFECT"),
        caller: get("CALLER"),
        extras_block: get("DETAIL"),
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
        trigger: Shown::sub(&trigger(c)),
        role: c.role.clone(),
        role_desc: Shown::note(&role_desc),
        caps: Shown::note(&caps),
        model: c.model.clone(),
        effect_mode: c.effect_mode.clone(),
        prompt_path: c.prompt_path.clone(),
        calls: calls.get(&c.runner).cloned().unwrap_or_default(),
        eval: evals.get(&c.runner).cloned(),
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
    let (at, word, text) = activity_parts(line)?;
    Some(Outcome {
        verdict: word.to_string(),
        ok: word_ok(word),
        at,
        text: Shown::note(text),
    })
}

/// The time, word and raw detail of an activity.log line: what a reader that parses the
/// detail reads, since [`parse_activity`]'s text is cleaned for display.
pub fn activity_parts(line: &str) -> Option<(Option<i64>, &str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (when, rest) = rest.split_once("] ")?;
    let rest = rest.strip_prefix("outcome=")?;
    let (word, text) = rest.split_once(' ').unwrap_or((rest, ""));
    Some((ts(when), word, text))
}

/// The lib that owns a runner's verdict words and their classes (fleet-states `agent-verdicts`).
const AGENT_PROOF: &str = include_str!("../../../lib/agent-proof.sh");

/// agent-proof.sh's two class lines, `AGENT_VERDICTS_BAD` and `AGENT_VERDICTS_WAIT`, read once.
fn verdict_classes() -> &'static HashMap<String, String> {
    static CLASSES: OnceLock<HashMap<String, String>> = OnceLock::new();
    CLASSES.get_or_init(|| {
        kv(
            AGENT_PROOF,
            &["AGENT_VERDICTS_BAD", "AGENT_VERDICTS_WAIT"],
            "",
        )
    })
}

/// A verdict word's class from agent-proof.sh: `AGENT_VERDICTS_BAD` fails, `AGENT_VERDICTS_WAIT`
/// waits, the rest pass. The hub's one reading of a verdict word; `jobs::systemd` reads a ledger
/// outcome through it.
pub(crate) fn word_ok(word: &str) -> Option<bool> {
    let has = |class: &str| {
        verdict_classes()
            .get(class)
            .is_some_and(|words| words.split_whitespace().any(|w| w == word))
    };
    if has("AGENT_VERDICTS_BAD") {
        Some(false)
    } else if has("AGENT_VERDICTS_WAIT") {
        None
    } else {
        Some(true)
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
            let mine: Vec<&Job> = runs.iter().filter(|j| j.job == c.runner).collect();
            let mut w = Worker {
                instructed: c.instructed(),
                next: timers
                    .get(&format!("{AGENTCTL_PREFIX}{}.service", c.runner))
                    .copied()
                    .filter(|&n| n > 0),
                why: activity.get(&c.runner).cloned(),
                called_by: Some(c.caller).filter(|v| !v.is_empty()),
                extras_block: c.extras_block,
                tier: c.tier,
                oversees: c.oversees,
                runner: c.runner,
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
                    verdict: j.result.clone(),
                    ok: j.ok,
                    at: j.finished,
                    text: Shown::default(),
                })
                .or_else(|| {
                    w.why.clone().map(|o| Outcome {
                        text: Shown::default(),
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
            .then_with(|| a.runner.cmp(&b.runner))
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

/// How far behind the record's newer lines `notes ingest import` can append a worker's line: it re-reads
/// each worker from two hours before the newest instant it took (notes-cli `ingest.rs` `lines_to_import`).
const IMPORT_LATE: i64 = 2 * 3600; // mechanism: notes-cli's import overlap, not an operator choice

/// The bytes [`record_day`] reads at a time, back from the end of the record.
const RECORD_CHUNK: u64 = 256 << 10; // mechanism: a read size, which no count or window depends on

/// The stages whose events `dispatch_counts` reads, as the notes CLI writes them (compact JSON).
const DISPATCH_STAGES: [&str; 3] = [
    r#""stage":"dispatch""#,
    r#""stage":"promote""#,
    r#""stage":"land""#,
];

/// The dispatch, promote and land lines of the chain record (`ingest.jsonl`) stamped at or after `since` (unix
/// seconds), oldest first, whatever the record's size. It is read back from the end a chunk at a time and stops
/// at the first line stamped more than [`IMPORT_LATE`] before `since`: the record is in stamp order but for the
/// lines an import appends late, so a busy day is read whole and a quiet one reads only its own bytes. A worker
/// out of reach for longer comes back with older lines, which end the read early until a prune puts the record
/// back in stamp order (notes-cli `ingest.rs` `prune`). It is this machine's: the fleet lease holder's holds
/// every dispatch event, since dispatch runs there and imports its workers' lines.
pub(crate) fn record_day(notes_state: &Path, since: i64) -> Result<String, String> {
    let p = notes_state.join("ingest.jsonl");
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    let mut f = match std::fs::File::open(&p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(err(e)),
    };
    let mut pos = f.metadata().map_err(err)?.len();
    let mut carry: Vec<u8> = vec![]; // the bytes from `pos` not yet read as lines
    let mut kept: Vec<String> = vec![]; // newest first
    'read: while pos > 0 {
        let n = RECORD_CHUNK.min(pos);
        pos -= n;
        let mut chunk = vec![0u8; n as usize];
        f.seek(SeekFrom::Start(pos)).map_err(err)?;
        f.read_exact(&mut chunk).map_err(err)?;
        chunk.append(&mut carry);
        carry = chunk;
        // Above the chunk the first line may be cut, so it waits for the next chunk.
        let whole = if pos == 0 {
            0
        } else {
            match carry.iter().position(|&b| b == b'\n') {
                Some(i) => i + 1,
                None => continue,
            }
        };
        for line in carry[whole..].rsplit(|&b| b == b'\n') {
            let Some(at) = record_stamp(line) else {
                continue;
            };
            if at < since - IMPORT_LATE {
                break 'read;
            }
            if at >= since
                && DISPATCH_STAGES
                    .iter()
                    .any(|s| line.windows(s.len()).any(|w| w == s.as_bytes()))
            {
                kept.push(format!("{}\n", String::from_utf8_lossy(line)));
            }
        }
        carry.truncate(whole);
    }
    Ok(kept.iter().rev().map(String::as_str).collect())
}

/// The `ts` a chain record line opens with (`{"ts":"<RFC 3339>",...`, as the notes CLI writes it), in unix seconds.
fn record_stamp(line: &[u8]) -> Option<i64> {
    let rest = line.strip_prefix(br#"{"ts":""#)?;
    let end = rest.iter().position(|&b| b == b'"')?;
    ts(std::str::from_utf8(&rest[..end]).ok()?)
}

/// Dispatch's events on the chain record at or after `since` (unix seconds), by verb: `started` and `reaped`
/// (dispatch's own), `filled` (a promote `promoted`, board to queue) and `settled` (a land `settled`). The notes
/// CLI writes the record compact, so a line of no such stage is passed over before it is parsed.
pub fn dispatch_counts(text: &str, since: i64) -> BTreeMap<String, u32> {
    #[derive(Deserialize)]
    struct Event {
        #[serde(default)]
        ts: String,
        #[serde(default)]
        stage: String,
        #[serde(default)]
        action: String,
    }
    let mut out = BTreeMap::new();
    for l in text
        .lines()
        .filter(|l| DISPATCH_STAGES.iter().any(|s| l.contains(s)))
    {
        let Ok(e) = serde_json::from_str::<Event>(l) else {
            continue;
        };
        let verb = match (e.stage.as_str(), e.action.as_str()) {
            ("dispatch", "started") => "started",
            ("dispatch", "reaped") => "reaped",
            ("promote", "promoted") => "filled",
            ("land", "settled") => "settled",
            _ => continue,
        };
        if ts(&e.ts).is_some_and(|t| t >= since) {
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
                live_rules: a.live.clone(),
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
        prompt_sha: a.prompt_sha.chars().take(7).collect(),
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
mod tests;
