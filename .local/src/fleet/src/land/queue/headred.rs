//! The hold on enqueueing a head the merge queue already removed on failed checks. Its merge_group run tested that
//! head on the base and the entries ahead of it, so enqueued again it fails the same way and restarts every entry
//! behind it. On 2026-12-29 dispatch's headless landings and lander sessions re-enqueued #7302, #7283, #7286 and #7325
//! three times each at a head the queue had removed, which made most of the day's 55 failed queue runs (ar-12031).
//! A removal counts when it came after the head reached the forge: its first check suite's createdAt (the push), else
//! its committedDate. One removal whose merge_group runs (one per workflow) failed or timed out no job, so only
//! cancelled ones (the runner's fault), gets one more enqueue, as a PR's infra red gets one rerun per head. A read that fails holds nothing, with a line.

use super::{graphql_vars, lastline, merge_group_runs, pull, run_jobs, RED_JOBS};
use crate::call::emit;
use crate::json::{self, Value};
use crate::land::pr::Pr;

/// The PR's queue state, its removals, and when HEAD reached the forge.
const QUERY: &str = "query($o: String!, $r: String!, $n: Int!, $h: GitObjectID!) { repository(owner: $o, name: $r) {
        pullRequest(number: $n) { isInMergeQueue timelineItems(last: 20, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt } } } }
        object(oid: $h) { ... on Commit { committedDate checkSuites(first: 50) { nodes { createdAt } } } } } }";

/// GitHub's reason for a removal on a red merge_group run (lowercase from gh, upper from the schema).
const FAILED_CHECKS: &str = "failed_checks";

/// The line that refuses the enqueue of HEAD, or None to enqueue it.
pub(super) fn refusal(pr: &Pr, base: &str, head: &str) -> Option<String> {
    let n = &pr.n;
    let out = match graphql_vars(pr, QUERY, &[("h", head)]) {
        Ok(out) => out,
        Err(e) => {
            emit(format!("merge: #{n}'s earlier merge queue removals could not be read ({}), so none holds the enqueue", lastline(&e)));
            return None;
        }
    };
    let ans = json::parse(&out).unwrap_or(Value::Null);
    let reds = reds_since_push(&ans)?;
    let (pushed, last) = (&reds.0, reds.1.last()?);
    let short: String = head.chars().take(8).collect();
    let why = |what: String| {
        format!("#{n} left {base}'s merge queue on failed checks at this head ({short}, {what}): enqueued again it tests the same code and fails the same way, restarting the entries behind it, so it is not enqueued; fix the red on the PR (fix-ci), or merge {base} in when it clashes with a PR that landed since, push, then re-run")
    };
    if reds.1.len() > 1 {
        return Some(why(format!(
            "removed {} times, last at {last}",
            reds.1.len()
        )));
    }
    let runs = match merge_group_runs(pr).and_then(|runs| entry_runs(&runs, base, n, pushed)) {
        Ok(runs) if runs.is_empty() => {
            return Some(why(format!(
                "removed at {last}, its merge_group runs not found"
            )))
        }
        Ok(runs) => runs,
        Err(e) => {
            return Some(why(format!(
                "removed at {last}, its merge_group runs unread: {}",
                lastline(&e)
            )))
        }
    };
    let mut red = Vec::new();
    for run in &runs {
        match run_jobs(pr, run, RED_JOBS) {
            Ok(jobs) if jobs.is_empty() => {}
            Ok(jobs) => red.push(format!("run {run}, failed: {jobs}")),
            Err(e) => red.push(format!("run {run}'s jobs unread: {}", lastline(&e))),
        }
    }
    if red.is_empty() {
        let ids = runs.join(", ");
        emit(format!("merge: #{n}'s one queue removal at this head failed no job in its merge_group runs ({ids}), only cancelled ones, so it is enqueued once more"));
        return None;
    }
    Some(why(format!("removed at {last}; {}", red.join("; "))))
}

/// The ids of the PR's merge_group runs (`gh-readonly-queue/BASE/pr-N-`, every workflow) created at or
/// after PUSHED that did not pass: a passed run has no red job to read.
fn entry_runs(runs: &str, base: &str, n: &str, pushed: &str) -> Result<Vec<String>, String> {
    let ans = json::parse(runs).ok_or("the run list is not JSON")?;
    let Value::Arr(list) = &ans else {
        return Err("the run list is not a list".into());
    };
    let prefix = format!("gh-readonly-queue/{base}/pr-{n}-");
    Ok(list
        .iter()
        .filter(|r| {
            r.at("headBranch")
                .as_str()
                .is_some_and(|b| b.starts_with(&prefix))
        })
        .filter(|r| r.at("createdAt").as_str().is_some_and(|t| t >= pushed))
        .filter(|r| r.at("conclusion").as_str() != Some("success"))
        .map(|r| r.at("databaseId").text())
        .collect())
}

/// When the head reached the forge and the failed-checks removals at or after it, oldest first; None for a PR
/// in the queue (a re-run waits on its entry) or an answer that names no head time.
fn reds_since_push(ans: &Value) -> Option<(String, Vec<String>)> {
    let p = pull(ans);
    if p.at("isInMergeQueue").truthy() {
        return None;
    }
    let commit = ans.at("data").at("repository").at("object");
    let suites = commit.at("checkSuites").at("nodes").items();
    let pushed = suites
        .iter()
        .filter_map(|s| s.at("createdAt").as_str())
        .min()
        .or_else(|| commit.at("committedDate").as_str())?
        .to_string();
    let reds = p
        .at("timelineItems")
        .at("nodes")
        .items()
        .iter()
        .filter(|e| {
            e.at("reason")
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(FAILED_CHECKS))
        })
        .filter_map(|e| e.at("createdAt").as_str())
        .filter(|t| *t >= pushed.as_str())
        .map(str::to_string)
        .collect();
    Some((pushed, reds))
}
