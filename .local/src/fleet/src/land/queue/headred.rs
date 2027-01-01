//! Where a PR stands with its base's merge queue (`standing`, dispatch's read of a parked PR), and the hold on enqueueing
//! a head the queue already removed on failed checks (`refusal`). Its merge_group run tested that
//! head on the base and the entries ahead of it, so enqueued again it fails the same way and restarts every entry
//! behind it. On 2026-12-29 dispatch's headless landings and lander sessions re-enqueued #7302, #7283, #7286 and #7325
//! three times each at a head the queue had removed, which made most of the day's 55 failed queue runs (ar-12031).
//! A removal counts when it came after the head reached the forge: its first check suite's createdAt (the push), else
//! its committedDate. One removal whose merge_group runs (one per workflow) failed or timed out no job, so only
//! cancelled ones or jobs that never got past checkout (a GitHub fetch stall, ar-12081: #7345 run 52595474957, job
//! 162749126405), both the runner's fault, and no `fast` shard `fail-fast` cut beside such a stall, gets one more enqueue, as a PR's infra red gets one rerun per head. A read that fails holds nothing, with a line.

use super::{gh_text, github_pr, graphql_vars, lastline, pull};
use crate::land::pr::Pr;
use fleet_base::call::{emit, strs};
use fleet_base::json::{self, Value};

/// The PR's queue state, its removals, and when HEAD reached the forge.
const QUERY: &str = "query($o: String!, $r: String!, $n: Int!, $h: GitObjectID!) { repository(owner: $o, name: $r) {
        pullRequest(number: $n) { state baseRefName autoMergeRequest { enabledAt } isInMergeQueue timelineItems(last: 20, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt actor { login } } } } }
        object(oid: $h) { ... on Commit { committedDate checkSuites(first: 50) { nodes { createdAt } } } } } }";

/// GitHub's reason for a removal on a red merge_group run (lowercase from gh, upper from the schema).
const FAILED_CHECKS: &str = "failed_checks";

/// GitHub's reason for a removal by a person, or by a dequeue.
const MANUAL: &str = "manual";

/// Where a PR stands with its base's merge queue at its head.
#[derive(Debug, PartialEq)]
pub(crate) enum Standing {
    /// In the queue, or armed to enter it: GitHub merges it with no session.
    Queued,
    /// Taken out by hand at this head, and by whom ("" unnamed): a hold, so nothing enqueues it but a person's landing
    /// (ar-12804).
    ByHand(String),
    /// Removed on failed checks at this head: the line that refuses its next enqueue.
    Red(String),
    /// Out of it, free to land.
    Free,
}

/// Where the GitHub PR PR_REF stands with its merge queue at HEAD; a failed read is Err with its last line.
pub(crate) fn standing(pr_ref: &str, head: &str) -> Result<Standing, String> {
    let pr = github_pr(pr_ref)?;
    let out = graphql_vars(&pr, QUERY, &[("h", head)]).map_err(|e| lastline(&e).to_string())?;
    let ans = json::parse(&out).unwrap_or(Value::Null);
    let p = pull(&ans);
    let Value::Bool(queued) = *p.at("isInMergeQueue") else {
        return Err(format!("no queue state in {}", lastline(&out)));
    };
    if p.at("state").as_str().is_some_and(|s| s != "OPEN") {
        return Ok(Standing::Free);
    }
    if queued || p.at("autoMergeRequest").truthy() {
        return Ok(Standing::Queued);
    }
    if let Some(who) = by_hand(&ans) {
        return Ok(Standing::ByHand(who));
    }
    let base = p.at("baseRefName").as_str().unwrap_or_default();
    match judge(&pr, base, head, &ans) {
        Judged::Red(line) => Ok(Standing::Red(line)),
        Judged::Unread(line) => Err(line),
        Judged::Clear | Judged::Again(_) => Ok(Standing::Free),
    }
}

/// Who took the PR out, when its last removal since the head's push was by hand.
fn by_hand(ans: &Value) -> Option<String> {
    let pushed = pushed_at(ans)?;
    let last = removals(ans)
        .iter()
        .rfind(|e| e.at("createdAt").as_str().is_some_and(|t| t >= pushed))?;
    let manual = last.at("reason").as_str()?.eq_ignore_ascii_case(MANUAL);
    let who = last.at("actor").at("login").as_str().unwrap_or_default();
    manual.then(|| who.to_string())
}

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
    match judge(pr, base, head, &ans) {
        Judged::Clear => None,
        Judged::Again(line) => {
            emit(line);
            None
        }
        Judged::Red(line) | Judged::Unread(line) => Some(line),
    }
}

/// What the head's failed-checks removals say of its next enqueue.
enum Judged {
    /// None since its push.
    Clear,
    /// One, the runner's fault: enqueue it once more, and the line that says so.
    Again(String),
    /// A red of its code: the line that refuses it.
    Red(String),
    /// Its runs or their jobs could not be read: a landing is refused as on a red, and dispatch waits a pass.
    Unread(String),
}

fn judge(pr: &Pr, base: &str, head: &str, ans: &Value) -> Judged {
    let n = &pr.n;
    let Some((pushed, reds)) = reds_since_push(ans) else {
        return Judged::Clear;
    };
    let Some(last) = reds.last() else {
        return Judged::Clear;
    };
    let short: String = head.chars().take(8).collect();
    let line = |what: String| {
        format!("#{n} left {base}'s merge queue on failed checks at this head ({short}, {what}): enqueued again it tests the same code and fails the same way, restarting the entries behind it, so it is not enqueued; fix the red on the PR (fix-ci), or merge {base} in when it clashes with a PR that landed since, push, then re-run")
    };
    let red = |what: String| Judged::Red(line(what));
    if reds.len() > 1 {
        return red(format!("removed {} times, last at {last}", reds.len()));
    }
    let runs = match merge_group_runs(pr).and_then(|runs| entry_runs(&runs, base, n, &pushed)) {
        Ok(runs) if runs.is_empty() => {
            return red(format!("removed at {last}, its merge_group runs not found"));
        }
        Ok(runs) => runs,
        Err(e) => {
            return Judged::Unread(line(format!(
                "removed at {last}, its merge_group runs unread: {}",
                lastline(&e)
            )));
        }
    };
    let (mut failed, mut unread) = (Vec::new(), false);
    for run in &runs {
        match run_jobs(pr, run).and_then(|jobs| code_red_jobs(&jobs)) {
            Ok(jobs) if jobs.is_empty() => {}
            Ok(jobs) => failed.push(format!("run {run}, failed: {jobs}")),
            Err(e) => {
                unread = true;
                failed.push(format!("run {run}'s jobs unread: {}", lastline(&e)));
            }
        }
    }
    if failed.is_empty() {
        let ids = runs.join(", ");
        return Judged::Again(format!("merge: #{n}'s one queue removal at this head failed no job past checkout in its merge_group runs ({ids}), only cancelled ones or jobs a fetch stall stopped at checkout, so it is enqueued once more"));
    }
    let what = line(format!("removed at {last}; {}", failed.join("; ")));
    if unread {
        Judged::Unread(what)
    } else {
        Judged::Red(what)
    }
}

/// The repo's merge_group run list, newest first.
fn merge_group_runs(pr: &Pr) -> Result<String, String> {
    let mut a = strs(&["run", "list"]);
    a.extend(pr.r());
    a.extend(strs(&[
        "--event",
        "merge_group",
        "--limit",
        "200",
        "--json",
        "databaseId,headBranch,conclusion,createdAt",
    ]));
    gh_text(&a, pr)
}

/// RUN's jobs, as JSON.
fn run_jobs(pr: &Pr, run: &str) -> Result<String, String> {
    let mut a = strs(&["run", "view", run]);
    a.extend(pr.r());
    a.extend(strs(&["--json", "jobs", "-q", ".jobs"]));
    gh_text(&a, pr)
}

/// The failed or timed-out jobs of a run (`gh run view --json jobs -q .jobs`) that got past checkout, joined by
/// ", ". A job `stopped_at_checkout` (the checkout or its retry) never ran the code, so it
/// is no red of it; a failed job with no steps read stays one. Beside such a job, a cancelled `fast tier (` shard
/// counts too when the stalled job is a `fast tier (` shard: in a queue run tests.yml's `fail-fast` cut it there, so whether its code is red is unknown.
fn code_red_jobs(jobs: &str) -> Result<String, String> {
    let Some(Value::Arr(list)) = json::parse(jobs) else {
        return Err("the jobs are not a JSON list".into());
    };
    let failed = |j: &Value| matches!(j.at("conclusion").as_str(), Some("failure" | "timed_out"));
    let shard = |j: &Value| {
        j.at("name")
            .as_str()
            .is_some_and(|n| n.starts_with("fast tier ("))
    };
    let stalled = list
        .iter()
        .any(|j| shard(j) && failed(j) && stopped_at_checkout(j));
    let cut_shard = |j: &Value| shard(j) && j.at("conclusion").as_str() == Some("cancelled");
    Ok(list
        .iter()
        .filter(|j| (failed(j) && !stopped_at_checkout(j)) || (stalled && cut_shard(j)))
        .filter_map(|j| j.at("name").as_str())
        .collect::<Vec<_>>()
        .join(", "))
}

/// Whether the first step of JOB that neither succeeded nor was skipped is a checkout, or the workflows' second try
/// at one ("Check out again after a stalled checkout"; the first try is continue-on-error, so it reads success).
/// A retry red for another cause (a ref that is gone) reads as a stall too: the cap of one more enqueue per head holds it.
fn stopped_at_checkout(job: &Value) -> bool {
    job.at("steps")
        .items()
        .iter()
        .find(|s| !matches!(s.at("conclusion").as_str(), Some("success" | "skipped")))
        .and_then(|s| s.at("name").as_str())
        .is_some_and(|n| {
            let n = n.to_ascii_lowercase();
            n.starts_with("run actions/checkout")
                || n == "checkout"
                || n.starts_with("checkout ")
                || n.starts_with("check out again after ")
        })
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

/// When the head reached the forge: its first check suite (the push), else its commit date.
fn pushed_at(ans: &Value) -> Option<&str> {
    let commit = ans.at("data").at("repository").at("object");
    let suites = commit.at("checkSuites").at("nodes").items();
    suites
        .iter()
        .filter_map(|s| s.at("createdAt").as_str())
        .min()
        .or_else(|| commit.at("committedDate").as_str())
}

/// The PR's removals from its queue, oldest first.
fn removals(ans: &Value) -> &[Value] {
    pull(ans).at("timelineItems").at("nodes").items()
}

/// When the head reached the forge and the failed-checks removals at or after it, oldest first; None for a PR
/// in the queue (a re-run waits on its entry) or an answer that names no head time.
fn reds_since_push(ans: &Value) -> Option<(String, Vec<String>)> {
    if pull(ans).at("isInMergeQueue").truthy() {
        return None;
    }
    let pushed = pushed_at(ans)?;
    let reds = removals(ans)
        .iter()
        .filter(|e| {
            e.at("reason")
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(FAILED_CHECKS))
        })
        .filter_map(|e| e.at("createdAt").as_str())
        .filter(|t| *t >= pushed)
        .map(str::to_string)
        .collect();
    Some((pushed.to_string(), reds))
}

#[cfg(test)]
mod tests {
    use super::code_red_jobs;

    /// A job as `gh run view --json jobs` lists it: NAME, its CONCLUSION, and the first step that did not succeed.
    fn job(name: &str, concl: &str, step: &str) -> String {
        format!(
            r#"{{"name":"{name}","conclusion":"{concl}","steps":[{{"name":"Set up job","conclusion":"success"}},{{"name":"{step}","conclusion":"{concl}"}}]}}"#
        )
    }

    fn reds(jobs: &[&String]) -> String {
        let list: Vec<&str> = jobs.iter().map(|j| j.as_str()).collect();
        code_red_jobs(&format!("[{}]", list.join(","))).unwrap()
    }

    /// Run 53107612711 (#8060): the first checkout is continue-on-error, so it reads success, and the retry is the red.
    #[test]
    fn a_stall_in_the_retry_checkout_is_stopped_at_checkout_ar_13385() {
        let after_checkout = |name: &str, step: &str| {
            format!(
                r#"{{"name":"{name}","conclusion":"failure","steps":[{{"name":"Run actions/checkout@v4","conclusion":"success"}},{{"name":"{step}","conclusion":"failure"}},{{"name":"Upload JUnit","conclusion":"success"}}]}}"#
            )
        };
        let stopped = |step: &str| {
            super::stopped_at_checkout(
                &fleet_base::json::parse(&after_checkout("lint", step)).unwrap(),
            )
        };
        let retry = "Check out again after a stalled checkout";
        assert!(stopped(retry));
        // skill-lint.yml's name for the same retry.
        assert!(stopped("Check out again after a failed checkout"));
        // Negative controls: a PR's own bad submodule pin fails the first, and the code the second.
        assert!(!stopped("Check out the muxpoon submodule for the ui tier"));
        assert!(!stopped("Fast tier shard"));

        let stall = after_checkout("fast tier (unit 1/9)", retry);
        assert_eq!(reds(&[&stall]), "");
        // The shard cut beside it still counts, as beside a first-checkout stall.
        let cut = job("fast tier (unit 5/9)", "cancelled", "Fast tier shard");
        assert_eq!(reds(&[&stall, &cut]), "fast tier (unit 5/9)");
    }

    #[test]
    fn a_shard_cut_beside_a_checkout_stall_counts_as_red_since_its_code_is_unread() {
        let stall = job(
            "fast tier (unit 3/24)",
            "failure",
            "Run actions/checkout@v4",
        );
        let cut = job("fast tier (unit 4/24)", "cancelled", "Run the shard");
        let lint_cut = job("lint", "cancelled", "Run lint");
        assert_eq!(reds(&[&stall, &cut, &lint_cut]), "fast tier (unit 4/24)");
        // Negative control: with no stall, a cancelled shard is the queue's cut, not a red.
        assert_eq!(reds(&[&cut, &lint_cut]), "");
        // The stall alone never ran the code.
        assert_eq!(reds(&[&stall]), "");
        // A stall outside the fast tier sets off no fail-fast there, so a cancelled shard beside it is the queue's cut.
        let rust_stall = job("rust crates (tests)", "failure", "Run actions/checkout@v4");
        assert_eq!(reds(&[&rust_stall, &cut]), "");
        let red = job("fast tier (unit 5/24)", "failure", "Run the shard");
        assert_eq!(reds(&[&red, &cut]), "fast tier (unit 5/24)");
    }
}
