//! The CI health ops (`super::super::health`): a default branch's red workflows, the PR-only
//! workflows no PR can start, a checkout's main health and the reds a PR is blamed for, what a
//! session does now, and its row's plan and slug words.

use super::super::health::{self, Activity, Rules};
use super::{exactly, need, only, pass_with, put, stdin_text, whole, words, NO_ANSWER};
use crate::call::{emit, Call};

/// The flags `main_health` and `main_blame` take beside the pass's.
const RULE_FLAGS: &[&str] = &[
    "--partial",
    "--stale-hours",
    "--deploy-probes",
    "--settle-min",
    "--suspects-max",
    "--pr-stuck-runs",
];

/// MAIN_STALE_HOURS: any finite number, as jq read it.
fn hours(c: &Call) -> Result<f64, String> {
    let v = need(c, "--stale-hours")?;
    v.parse::<f64>()
        .ok()
        .filter(|h| h.is_finite())
        .ok_or(format!("{}: --stale-hours {v:?} is not a number", c.op))
}

fn rules(c: &Call) -> Result<Rules<'_>, String> {
    Ok(Rules {
        partial: need(c, "--partial")?,
        stale_hours: hours(c)?,
        deploy_probes: need(c, "--deploy-probes")?,
        settle_min: whole(c, "--settle-min")?,
        suspects_max: whole(c, "--suspects-max")? as usize,
        stuck_runs: health::stuck_runs(need(c, "--pr-stuck-runs")?),
    })
}

/// The ops over stdin or words alone, which read no pass.
fn plain_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "main-state" => {
            only(c, &["--partial", "--stale-hours"])?;
            exactly(c, 0)?;
            let r = Rules {
                partial: need(c, "--partial")?,
                stale_hours: hours(c)?,
                deploy_probes: "",
                settle_min: 0,
                suspects_max: 0,
                stuck_runs: 0,
            };
            put(&health::main_state(&stdin_text(c)?, &r)?);
        }
        "pr-stuck" => {
            only(c, &["--runs", "--stale-hours"])?;
            exactly(c, 0)?;
            let n = health::stuck_runs(need(c, "--runs")?);
            put(&health::pr_stuck(&stdin_text(c)?, n, hours(c)?)?);
        }
        "phases-word" => {
            only(c, &[])?;
            let [plan, inplan, done, total] = words::<4>(c)?;
            emit(health::phases_word(plan, inplan, done, total));
        }
        "own-slugs" => {
            only(c, &[])?;
            let [owner] = words::<1>(c)?;
            put(health::own_slugs(owner));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The health ops: main-state, pr-stuck, main-health, main-blame, activity, phases-word, own-slugs.
pub(super) fn op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "main-health" => {
            let p = pass_with(c, RULE_FLAGS)?;
            let [dir] = words::<1>(c)?;
            emit(health::main_health(&p, dir, &rules(c)?));
        }
        "main-blame" => {
            let p = pass_with(c, RULE_FLAGS)?;
            let [dir, pr] = words::<2>(c)?;
            match health::main_blame(&p, dir, pr, &rules(c)?) {
                Some(s) => emit(s),
                None => return Ok(NO_ANSWER),
            }
        }
        "activity" => {
            let p = pass_with(c, &["--edit-re"])?;
            let [status, job, doing, dir, branch, head, now] = words::<7>(c)?;
            let now = now
                .parse()
                .map_err(|_| format!("{}: now {now:?} is not an epoch", c.op))?;
            let a = Activity {
                status,
                job,
                doing,
                dir,
                branch,
                head,
                now,
                edit_re: need(c, "--edit-re")?,
            };
            emit(health::activity(&p, &a));
        }
        _ => return plain_op(c),
    }
    Ok(0)
}
