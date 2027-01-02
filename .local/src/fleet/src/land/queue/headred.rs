//! Where a PR stands with its base's merge queue (`standing`, dispatch's read of a parked PR), and the hold on enqueueing
//! a head the queue already removed on failed checks (`refusal`). Its merge_group run tested that
//! head on the base and the entries ahead of it, so enqueued again it fails the same way and restarts every entry
//! behind it. On 2026-12-29 dispatch's headless landings and lander sessions re-enqueued #7302, #7283, #7286 and #7325
//! three times each at a head the queue had removed, which made most of the day's 55 failed queue runs (ar-12031).
//! A removal counts when it came after the head reached the forge: its first check suite's createdAt (the push), else
//! its committedDate. Each queue entry since then (one `gh-readonly-queue` branch, one merge_group run per workflow)
//! is read: a job past checkout that failed or timed out, or a `fast` shard `fail-fast` cut beside a checkout stall,
//! refuses. An entry only cancelled is a queue restart and never counts (ar-13119: #7971 was refused on one plus a
//! stall); one entry stopped at checkout (a GitHub fetch stall, ar-12081: #7345 run 52595474957, job 162749126405),
//! the runner's fault, gets one more enqueue, as a PR's infra red gets one rerun per head, and a second refuses. A
//! read of the removals that fails holds nothing, with a line.

use super::{gh_text, github_pr, graphql_vars, lastline, pull};
use crate::land::pr::Pr;
use fleet_base::call::{emit, strs};
use fleet_base::json::{self, Value};

/// The PR's queue state, its removals and entries, and when HEAD reached the forge.
const QUERY: &str = "query($o: String!, $r: String!, $n: Int!, $h: GitObjectID!) { repository(owner: $o, name: $r) {
        pullRequest(number: $n) { state baseRefName autoMergeRequest { enabledAt } isInMergeQueue timelineItems(last: 20, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt actor { login } } } } added: timelineItems(last: 50, itemTypes: [ADDED_TO_MERGE_QUEUE_EVENT]) { nodes { ... on AddedToMergeQueueEvent { createdAt } } } }
        object(oid: $h) { ... on Commit { committedDate checkSuites(first: 50) { nodes { createdAt } } } } } }";

/// GitHub's reason for a removal on a red merge_group run (lowercase from gh, upper from the schema).
const FAILED_CHECKS: &str = "failed_checks";

/// GitHub's reason for a removal by a person, or by a dequeue.
const MANUAL: &str = "manual";

/// The job that only adds up the others (tests.yml `gate`, `if: always()`).
const GATE: &str = "gate";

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
    /// Only the runner's fault: enqueue it once more, and the line that says so.
    Again(String),
    /// A red of its code: the line that refuses it.
    Red(String),
    /// Its runs or their jobs could not be read: a landing is refused as on a red, and dispatch waits a pass.
    Unread(String),
}

fn judge(pr: &Pr, base: &str, head: &str, ans: &Value) -> Judged {
    let n = &pr.n;
    let Some((from, reds)) = reds_since_push(ans) else {
        return Judged::Clear;
    };
    let Some(last) = reds.last() else {
        return Judged::Clear;
    };
    let short: String = head.chars().take(8).collect();
    let line = |what: String| {
        format!("#{n} left {base}'s merge queue on failed checks at this head ({short}, {what}): enqueued again it tests the same code and fails the same way, restarting the entries behind it, so it is not enqueued; fix the red on the PR (fix-ci), or merge {base} in when it clashes with a PR that landed since, push, then re-run")
    };
    let removed = removed(reds.len(), last);
    let list = merge_group_runs(pr, &from, last);
    // A list as long as the limit may leave out a red run. It stays that long, so it refuses, and a push clears it.
    let full = |l: &String| json::parse(l).is_some_and(|l| l.items().len() >= RUN_LIMIT);
    if list.as_ref().is_ok_and(full) {
        return Judged::Red(line(format!(
            "{removed}, its merge_group runs among {RUN_LIMIT} or more since it was queued, past what one list returns"
        )));
    }
    let runs = match list.and_then(|runs| entry_runs(&runs, base, n, &from)) {
        Ok(runs) if runs.is_empty() => {
            return Judged::Red(line(format!("{removed}, its merge_group runs not found")));
        }
        Ok(runs) => runs,
        Err(e) => {
            return Judged::Unread(line(format!(
                "{removed}, its merge_group runs unread: {}",
                lastline(&e)
            )));
        }
    };
    let read: Vec<(String, String, Run)> = runs
        .into_iter()
        .map(|(entry, run, concl)| {
            let v = run_jobs(pr, &run)
                .and_then(|jobs| run_verdict(&jobs, &concl))
                .unwrap_or_else(|e| Run::Unread(lastline(&e).to_string()));
            (entry, run, v)
        })
        .collect();
    match verdict(&read) {
        Verdict::Enqueue { stall, cut } => {
            Judged::Again(format!("merge: #{n}'s queue removals at this head failed no job past checkout in their merge_group runs ({}): {cut} entr{} only cancelled (a queue restart) and {stall} stopped at checkout by a fetch stall, both the runner's fault, so it is enqueued once more", read.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(", "), if cut == 1 { "y" } else { "ies" }))
        }
        Verdict::Refuse(what) => Judged::Red(line(format!("{removed}; {what}"))),
        Verdict::Unread(what) => Judged::Unread(line(format!("{removed}; {what}"))),
    }
}

/// "removed at LAST", or "removed K times, last at LAST" for more than one removal.
fn removed(k: usize, last: &str) -> String {
    if k == 1 {
        format!("removed at {last}")
    } else {
        format!("removed {k} times, last at {last}")
    }
}

/// What one merge_group run says of the code at the head: a job past checkout failed, a job stopped at checkout
/// (a fetch stall), neither (cancelled, a queue restart), or nothing, its jobs unread for this reason.
#[derive(Debug, PartialEq)]
enum Run {
    Red(String),
    Stall,
    Cut,
    Unread(String),
}

#[derive(Debug, PartialEq)]
enum Verdict {
    /// STALL entries stopped at checkout (at most one) and CUT ones only cancelled.
    Enqueue {
        stall: usize,
        cut: usize,
    },
    Refuse(String),
    /// A run's jobs could not be read, so the head is neither red nor clear.
    Unread(String),
}

/// The verdict on the head from its merge_group runs since the push, as (entry branch, run id, Run). A queue entry is
/// one `gh-readonly-queue` branch, all its workflows' runs. Any unread run leaves the head unread, else any red one
/// refuses. An entry whose runs were only cancelled is a queue restart, no fault of the head, so it never counts; one
/// entry stopped at checkout gets the one more enqueue a PR's infra red gets per head, and a second refuses, since two
/// stalls at one head are the pool's or the code's (ar-13119: #7971 was refused on a cancelled entry plus one stall).
fn verdict(runs: &[(String, String, Run)]) -> Verdict {
    let held: Vec<String> = runs
        .iter()
        .filter_map(|(_, id, v)| match v {
            Run::Red(jobs) => Some(format!("run {id}, failed: {jobs}")),
            Run::Unread(why) => Some(format!("run {id}'s jobs unread: {why}")),
            Run::Stall | Run::Cut => None,
        })
        .collect();
    if runs.iter().any(|r| matches!(r.2, Run::Unread(_))) {
        return Verdict::Unread(held.join("; "));
    }
    if !held.is_empty() {
        return Verdict::Refuse(held.join("; "));
    }
    let mut entries: Vec<(&str, bool)> = Vec::new();
    for (entry, _, v) in runs {
        let stalled = *v == Run::Stall;
        match entries.iter_mut().find(|e| e.0 == entry.as_str()) {
            Some(e) => e.1 |= stalled,
            None => entries.push((entry.as_str(), stalled)),
        }
    }
    let stall = entries.iter().filter(|e| e.1).count();
    if stall > 1 {
        let ids: Vec<&str> = runs
            .iter()
            .filter(|r| r.2 == Run::Stall)
            .map(|r| r.1.as_str())
            .collect();
        return Verdict::Refuse(format!(
            "{stall} queue entries stopped at checkout (runs {}), past the one more enqueue a head gets for a runner fault",
            ids.join(", ")
        ));
    }
    Verdict::Enqueue {
        stall,
        cut: entries.len() - stall,
    }
}

/// The Run of JOBS (`gh run view --json jobs -q .jobs`) of a run that concluded CONCL. Only a run that itself
/// concluded cancelled is a Cut: a failed or timed-out run with no job past checkout to name (no jobs, a job killed at
/// `timeout-minutes` read cancelled) failed on its own, so it stays red.
fn run_verdict(jobs: &str, concl: &str) -> Result<Run, String> {
    let red = code_red_jobs(jobs)?;
    if !red.is_empty() {
        return Ok(Run::Red(red));
    }
    let list = json::parse(jobs).unwrap_or(Value::Null);
    let stalled = list.items().iter().any(|j| {
        matches!(j.at("conclusion").as_str(), Some("failure" | "timed_out"))
            && stopped_at_checkout(j)
    });
    Ok(if stalled {
        Run::Stall
    } else if concl == "cancelled" {
        Run::Cut
    } else {
        Run::Red(format!(
            "the run concluded {concl} with no job past checkout to name"
        ))
    })
}

/// The most runs one read of the list takes: GitHub returns no more than 1000 for a filtered list.
const RUN_LIMIT: usize = 1000; // limit(fact): the most GitHub returns for a filtered run list

/// The repo's merge_group runs created FROM the head's first red entry to its LAST removal, newest first. The list holds
/// every PR's runs (200 covered 5.5 hours on 2027-01-02), so the newest ones say nothing of a head judged later
/// (#7747: refused as "not found" 4 hours after its removal).
fn merge_group_runs(pr: &Pr, from: &str, last: &str) -> Result<String, String> {
    let mut a = strs(&["run", "list"]);
    a.extend(pr.r());
    a.extend(strs(&[
        "--event",
        "merge_group",
        "--created",
        &format!("{from}..{last}"),
        "--limit",
        &RUN_LIMIT.to_string(),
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
/// is no red of it; a failed job with no steps read stays one. tests.yml's `gate` is red whenever a job it needs is,
/// so it counts only when no other job failed or was cut: it names no code of its own. Beside a stalled job, a cancelled `fast tier (` shard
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
    let cut = |j: &Value| j.at("conclusion").as_str() == Some("cancelled");
    let cut_shard = |j: &Value| shard(j) && cut(j);
    let gate = |j: &Value| j.at("name").as_str() == Some(GATE);
    let other = list.iter().any(|j| !gate(j) && (failed(j) || cut(j)));
    Ok(list
        .iter()
        .filter(|j| !(other && gate(j)))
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

/// The PR's merge_group runs (`gh-readonly-queue/BASE/pr-N-`, every workflow) created at or after PUSHED that did
/// not pass, as (head branch, run id, conclusion): a passed run has no red job to read, and the branch names its
/// queue entry.
fn entry_runs(
    runs: &str,
    base: &str,
    n: &str,
    pushed: &str,
) -> Result<Vec<(String, String, String)>, String> {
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
        .map(|r| {
            (
                r.at("headBranch").text(),
                r.at("databaseId").text(),
                r.at("conclusion").text(),
            )
        })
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

/// When the head's first red entry was queued (red_entry) and its failed-checks removals, oldest first; None for a PR
/// in the queue (a re-run waits on its entry) or an answer that names no head time.
fn reds_since_push(ans: &Value) -> Option<(String, Vec<String>)> {
    if pull(ans).at("isInMergeQueue").truthy() {
        return None;
    }
    let pushed = pushed_at(ans)?;
    let reds: Vec<String> = removals(ans)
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
    let from = reds.first().and_then(|r| red_entry(ans, pushed, r));
    Some((from.unwrap_or(pushed).to_string(), reds))
}

/// When the entry that the removal at RED ended was queued, its last one since the push: a head can wait days
/// between its push and the queue, longer than one list of runs covers. None when no entry is named.
fn red_entry<'a>(ans: &'a Value, pushed: &str, red: &str) -> Option<&'a str> {
    let added = pull(ans).at("added").at("nodes").items().iter();
    added
        .filter_map(|e| e.at("createdAt").as_str())
        .filter(|t| *t >= pushed && *t <= red)
        .max()
}

#[cfg(test)]
mod tests {
    use super::{code_red_jobs, run_verdict, verdict, Run, Verdict};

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

    fn entry(branch: &str, id: &str, v: Run) -> (String, String, Run) {
        (
            format!("gh-readonly-queue/main/pr-7971-{branch}"),
            id.into(),
            v,
        )
    }

    #[test]
    fn a_run_stopped_at_checkout_is_a_stall_and_one_only_cancelled_is_a_cut() {
        let stall = job("lint", "failure", "Run actions/checkout@v4");
        let cut = job("lint", "cancelled", "Run lint");
        let red = job("lint", "failure", "Run lint");
        assert_eq!(
            run_verdict(&format!("[{stall}]"), "failure"),
            Ok(Run::Stall)
        );
        assert_eq!(run_verdict(&format!("[{cut}]"), "cancelled"), Ok(Run::Cut));
        assert_eq!(run_verdict("[]", "cancelled"), Ok(Run::Cut));
        // NEGATIVE CONTROL: a run that failed on its own with no job to name (none, or one killed at timeout-minutes
        // read cancelled) is no queue restart.
        assert!(matches!(run_verdict("[]", "failure"), Ok(Run::Red(_))));
        assert!(matches!(
            run_verdict(&format!("[{cut}]"), "failure"),
            Ok(Run::Red(_))
        ));
        assert_eq!(
            run_verdict(&format!("[{cut},{red}]"), "failure"),
            Ok(Run::Red("lint".into()))
        );
    }

    /// The `gate` job fails in every run another job did not pass, so each run below read as a red of `gate`.
    #[test]
    fn a_gate_red_only_for_another_jobs_stall_or_cut_is_no_red_of_the_code() {
        let gate = job("gate", "failure", "Every gating job passed");
        // #7971 run 53056911619, and #7345 run 52595474957 the same with unit 21/24.
        let stall = job(
            "fast tier (unit 4/24)",
            "failure",
            "Check out again after a stalled checkout",
        );
        assert_eq!(
            run_verdict(&format!("[{stall},{gate}]"), "failure"),
            Ok(Run::Stall)
        );
        // #7971 run 53055456691: a queue restart cut its shards.
        let cut = job("fast tier (unit 5/24)", "cancelled", "Fast tier shard");
        assert_eq!(
            run_verdict(&format!("[{cut},{gate}]"), "cancelled"),
            Ok(Run::Cut)
        );
        // NEGATIVE CONTROLS: the job whose code failed is named without the gate, a run that failed with a job killed
        // at its timeout stays red, and a gate that failed alone is its own red.
        let red = job("lint", "failure", "Run lint");
        assert_eq!(reds(&[&red, &gate]), "lint");
        assert!(matches!(
            run_verdict(&format!("[{cut},{gate}]"), "failure"),
            Ok(Run::Red(_))
        ));
        let green = job("lint", "success", "Run lint");
        assert_eq!(reds(&[&green, &gate]), "gate");
    }

    #[test]
    fn a_head_whose_only_non_green_entries_are_cancelled_or_stalled_is_enqueued() {
        // #7971: run 53055456691 cancelled by a queue restart, then run 53056911619 stopped at checkout.
        let runs = [
            entry("aaa", "53055456691", Run::Cut),
            entry("aaa", "53055456692", Run::Cut),
            entry("bbb", "53056911619", Run::Stall),
            entry("bbb", "53056911620", Run::Cut),
        ];
        assert_eq!(verdict(&runs), Verdict::Enqueue { stall: 1, cut: 1 });
        // Cancelled entries alone, however many, never count.
        let cuts = [
            entry("a", "1", Run::Cut),
            entry("b", "2", Run::Cut),
            entry("c", "3", Run::Cut),
        ];
        assert_eq!(verdict(&cuts), Verdict::Enqueue { stall: 0, cut: 3 });
    }

    #[test]
    fn a_code_red_or_a_second_stall_at_the_head_is_refused() {
        // NEGATIVE CONTROL: a job past checkout failed in any entry refuses, beside cancelled ones.
        let red = [
            entry("a", "1", Run::Cut),
            entry("b", "2", Run::Red("rust crates (tests)".into())),
        ];
        assert_eq!(
            verdict(&red),
            Verdict::Refuse("run 2, failed: rust crates (tests)".into())
        );
        // NEGATIVE CONTROL: the one more enqueue per head for a stall is spent by the first.
        let stalls = [entry("a", "1", Run::Stall), entry("b", "2", Run::Stall)];
        assert!(
            matches!(verdict(&stalls), Verdict::Refuse(w) if w.contains("2 queue entries stopped at checkout"))
        );
        // Jobs gh could not read are no red, so dispatch spends no fix try on them, and no clear head either.
        let unread = [
            entry("a", "1", Run::Cut),
            entry("b", "2", Run::Unread("HTTP 502".into())),
        ];
        assert_eq!(
            verdict(&unread),
            Verdict::Unread("run 2's jobs unread: HTTP 502".into())
        );
        // Two workflows of one entry stalled are still one entry.
        let one = [entry("a", "1", Run::Stall), entry("a", "2", Run::Stall)];
        assert_eq!(verdict(&one), Verdict::Enqueue { stall: 1, cut: 0 });
    }
}
