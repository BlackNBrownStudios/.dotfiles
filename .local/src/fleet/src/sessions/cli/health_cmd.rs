//! The CI health ops (`super::super::health`): a default branch's red workflows, the PR-only
//! workflows no PR can start, a checkout's main health and the reds a PR is blamed for, what a
//! session does now, and its row's plan and slug words.

use super::super::bucket::Rule;
use super::super::health::{self, Activity, Rules};
use super::super::stops::{self, Edits};
use super::{exactly, names_of, need, only, pass_with, put, whole, words, NO_ANSWER};
use crate::call::{emit, Call};

/// The flags `main_health` and `main_blame` take beside the pass's.
pub(super) const RULE_FLAGS: &[&str] = &[
    "--partial",
    "--stale-hours",
    "--deploy-probes",
    "--settle-min",
    "--suspects-max",
    "--pr-stuck-runs",
];

/// The bucket rule's flags edited-blockers takes beside RULE_FLAGS; `--bucket-idle-min` is
/// FLEET_IDLE_MIN, since the pass's own `--idle-min` is FLEET_GREEN_IDLE_MIN.
pub(super) const BUCKET_FLAGS: &[&str] = &[
    "--bucket-idle-min",
    "--stale-min",
    "--hung",
    "--ended",
    "--canary",
];

/// MAIN_STALE_HOURS: any finite number, as jq read it.
fn hours(c: &Call) -> Result<f64, String> {
    let v = need(c, "--stale-hours")?;
    v.parse::<f64>()
        .ok()
        .filter(|h| h.is_finite())
        .ok_or(format!("{}: --stale-hours {v:?} is not a number", c.op))
}

pub(super) fn rules(c: &Call) -> Result<Rules<'_>, String> {
    Ok(Rules {
        partial: need(c, "--partial")?,
        stale_hours: hours(c)?,
        deploy_probes: need(c, "--deploy-probes")?,
        settle_min: whole(c, "--settle-min")?,
        suspects_max: whole(c, "--suspects-max")? as usize,
        stuck_runs: health::stuck_runs(need(c, "--pr-stuck-runs")?),
    })
}

/// The bucket rule from `BUCKET_FLAGS`.
pub(super) fn bucket_rule(c: &Call) -> Result<Rule, String> {
    Ok(Rule {
        idle_min: whole(c, "--bucket-idle-min")?,
        stale_min: whole(c, "--stale-min")?,
        hung: need(c, "--hung")?.to_string(),
        ended: need(c, "--ended")?.to_string(),
        canary: need(c, "--canary")?.to_string(),
    })
}

/// The ops over stdin or words alone, which read no pass.
fn plain_op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "main-state" => {
            only(c, &["--partial", "--stale-hours"])?;
            exactly(c, 0)?;
            let (partial, h) = (need(c, "--partial")?, hours(c)?);
            put(&health::main_state(&c.stdin_text()?, partial, h)?);
        }
        "pr-stuck" => {
            only(c, &["--runs", "--stale-hours"])?;
            exactly(c, 0)?;
            let n = health::stuck_runs(need(c, "--runs")?);
            put(&health::pr_stuck(&c.stdin_text()?, n, hours(c)?)?);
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

/// The health ops: main-state, pr-stuck, main-health, main-blame, activity, phases-word, own-slugs,
/// and edited-blockers, which reads main's health in each repository a session edited.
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
        "edited-blockers" => {
            let flags: Vec<&str> = RULE_FLAGS.iter().chain(BUCKET_FLAGS).copied().collect();
            let p = pass_with(c, &flags)?;
            let [cwd, edited, sid, tops, names] = words::<5>(c)?;
            let rule = bucket_rule(c)?;
            let e = Edits {
                cwd,
                edited,
                sid,
                tops,
                names: names_of(c, names)?,
            };
            put(&stops::edited_work_blockers(&p, &rules(c)?, &rule, &e));
        }
        _ => return plain_op(c),
    }
    Ok(0)
}
