//! The workers part: one row per configured runner, from agentctl's run ledger, each runner's
//! `activity.log` and standing hold, the user timers, and what it spent (`crate::fleet_cost`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::Serialize;

use super::{runner, tail, ts, Conf, Paths, Registry, RunnerScore};
use crate::costs::DAY;
use crate::display::Shown;
use crate::jobs::systemd::AGENTCTL_PREFIX;
use crate::jobs::{Job, State};

pub(crate) const ACTIVITY_TAIL: u64 = 16 << 10;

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
    /// 1 for a supervisor (the conf's `TIER=1`), else 2.
    pub tier: u8,
    /// The live sessions a tier 1 runner counts: `sessions` or `dispatched` (the conf's `OVERSEES=`).
    pub oversees: String,
}

/// Fewer finished runs than this in the week say nothing about a usual length.
const USUAL_RUNS: usize = 3;

/// One run in ten passes `usual_s` by definition, so a run this short is never overdue: a
/// three-second runner would otherwise jump the table for a moment at every slow start.
const OVERDUE_FLOOR_S: i64 = 60;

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

/// Each runner's last-24h cost from the file Costs' fleet figure reads, so a runner's dollars
/// match there. A stale file still counts, with a note saying how old.
pub(super) fn spent_24h(
    paths: &Paths,
    at: i64,
    errors: &mut Vec<String>,
) -> BTreeMap<String, crate::fleet_cost::Cut> {
    crate::fleet_cost::load(&paths.fleet_cost)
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
        })
}

/// A worker with its cost, next try, registry, judge score and hold.
pub(super) fn dress(
    w: &mut Worker,
    paths: &Paths,
    spent: &BTreeMap<String, crate::fleet_cost::Cut>,
    regs: &HashMap<String, Registry>,
    scores: &HashMap<String, RunnerScore>,
    held: &HashMap<String, (i64, String)>,
) {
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

/// A runner's newest outcome in its inbox's activity.log, keyed by the runner.
pub(super) fn last_activity(c: &Conf) -> Option<(String, Outcome)> {
    let (text, _) = tail(&c.inbox.join("activity.log"), ACTIVITY_TAIL).ok()?;
    Some((
        c.runner.clone(),
        text.lines().rev().find_map(parse_activity)?,
    ))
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

/// A verdict word's class from agent-proof.sh: `AGENT_VERDICTS_BAD` fails, `AGENT_VERDICTS_WAIT`
/// waits, the rest pass. The hub's one reading of a verdict word; `jobs::systemd` reads a ledger
/// outcome through it.
pub(crate) fn word_ok(word: &str) -> Option<bool> {
    if agent_core::verdicts::is_bad(word) {
        Some(false)
    } else if agent_core::verdicts::is_wait(word) {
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
                next: timers
                    .get(&format!("{AGENTCTL_PREFIX}{}.service", c.runner))
                    .copied()
                    .filter(|&n| n > 0),
                why: activity.get(&c.runner).cloned(),
                called_by: Some(c.caller).filter(|v| !v.is_empty()),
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
pub(super) fn read_held(dir: &Path) -> Option<(i64, String)> {
    let since = std::fs::read_to_string(dir.join("held_since")).ok()?;
    let why = std::fs::read_to_string(dir.join("held_why")).unwrap_or_default();
    Some((since.trim().parse().ok()?, why.trim().to_string()))
}

/// The 90th percentile of `lengths`, nearest rank; None under `USUAL_RUNS` of them.
pub(super) fn usual(mut lengths: Vec<i64>) -> Option<i64> {
    if lengths.len() < USUAL_RUNS {
        return None;
    }
    lengths.sort_unstable();
    agent_core::percentile(&lengths, 90).copied()
}
