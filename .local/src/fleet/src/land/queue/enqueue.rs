//! The merge on scripted gh: the enqueue and the read that finds it in the queue, the direct merges, and the head the
//! queue dropped. These were agent_land_merge_queue.bats cases.

use super::headred::{standing, Standing};
use super::*;
use fleet_base::test_util::calls::Script;

pub(crate) const HEAD: &str = "0123456789abcdef";
/// The read of the entry (ENTRY_QUERY), apart from headred's.
const READ: &str = "id state mergeable";
const RUNS: &str = "gh run list";
const JOBS: &str = "gh run view";

/// A GraphQL answer naming the PR as PULL.
pub(super) fn answer(pull: &str) -> String {
    format!(r#"{{"data":{{"repository":{{"pullRequest":{pull}}}}}}}"#)
}

const IN_QUEUE: &str = r#"{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":null}"#;
const MERGED: &str = r#"{"state":"MERGED"}"#;
/// Armed, and not in the queue yet: the gap before isInMergeQueue reads the enqueue, or an unmet requirement.
const ARMED: &str = r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"}}"#;
const CONFLICTING: &str = r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"mergeable":"CONFLICTING"}"#;

/// The merge_group run of this entry, its STATUS and CONCLUSION, beside another PR's.
fn runs(status: &str, conclusion: &str) -> String {
    format!(
        r#"[{{"databaseId":7,"headBranch":"gh-readonly-queue/main/pr-41-aaaa","status":"completed","conclusion":"success","createdAt":"2026-12-15T00:01:00Z"}},{{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"{status}","conclusion":"{conclusion}","createdAt":"2026-12-15T00:01:00Z"}}]"#
    )
}

/// `gh run view --json jobs -q .jobs`: each (name, conclusion, the first step that did not succeed).
fn jobs(list: &[(&str, &str, &str)]) -> String {
    let each: Vec<String> = list
        .iter()
        .map(|(n, c, step)| format!(r#"{{"name":"{n}","conclusion":"{c}","steps":[{{"name":"Set up job","conclusion":"success"}},{{"name":"{step}","conclusion":"{c}"}}]}}"#))
        .collect();
    format!("[{}]", each.join(","))
}

/// The read of the head's earlier queue removals (headred), before the enqueue.
const PRIOR: &str = "isInMergeQueue timelineItems";
/// The head's first check suite, its push to the forge: removals from here on are this head's.
const PUSHED: &str = r#"{"committedDate":"2026-12-14T23:50:00Z","checkSuites":{"nodes":[{"createdAt":"2026-12-15T00:01:00Z"},{"createdAt":"2026-12-15T00:00:00Z"}]}}"#;

/// The prior read's answer: the PR as PULL and the head commit as COMMIT.
fn prior(pull: &str, commit: &str) -> String {
    format!(r#"{{"data":{{"repository":{{"pullRequest":{pull},"object":{commit}}}}}}}"#)
}

/// PR #42 out of the queue, removed on failed checks at each of AT.
fn ejected(at: &[&str]) -> String {
    let nodes: Vec<String> = at
        .iter()
        .map(|t| format!(r#"{{"reason":"failed_checks","createdAt":"{t}"}}"#))
        .collect();
    format!(
        r#"{{"baseRefName":"main","isInMergeQueue":false,"timelineItems":{{"nodes":[{}]}}}}"#,
        nodes.join(",")
    )
}

/// An enqueue of a head the queue never removed: the prior read finds no removal, then gh pr merge.
fn enqueues(s: &Script) {
    s.ok(PRIOR, &prior(&ejected(&[]), PUSHED));
    s.ok("gh pr merge", "");
}

/// The queue reads PULLS answer in order, the last one repeating.
fn reads(s: &Script, pulls: &[&str]) {
    for p in pulls {
        s.ok(READ, &answer(p));
    }
}

/// The merge of #42 (o/r) at HEAD onto main, squashed, a poll of 30s, as the switches in EXTRA ask (`--method M`, the
/// last one counting, `--queue`, `--cross`, `--admin`).
fn merge_of(extra: &[&str]) -> (i32, String) {
    let at = |flag: &str| extra.iter().rposition(|a| *a == flag).map(|i| extra[i + 1]);
    let on = |flag: &str| extra.contains(&flag);
    let m = Merge {
        method: at("--method").unwrap_or("--squash"),
        base: "main",
        queue: on("--queue"),
        first: on("--first"),
        cross: on("--cross"),
        admin: on("--admin"),
        poll: 30,
    };
    let pr = Pr::new(["42", "", "", "o/r#42"]);
    merge(&pr, HEAD, &m)
}

/// An enqueue.
fn queued() -> (i32, String) {
    merge_of(&["--queue"])
}

const HELD: (i32, String) = (QUEUED, String::new());

#[test]
fn a_queue_base_enqueues_the_pr_pinned_to_head_with_auto_and_ends_at_the_first_read_of_it_queued() {
    let s = Script::new();
    enqueues(&s);
    // a read in the gap before isInMergeQueue shows the enqueue is no verdict
    reads(&s, &[ARMED, IN_QUEUE, MERGED]);
    assert_eq!(queued(), HELD);
    let log = s.log();
    assert!(log[0].contains(PRIOR), "{}", log[0]);
    assert_eq!(
        log[1],
        format!("gh pr merge 42 --squash --auto --match-head-commit {HEAD}")
    );
    // it never waits on for the merge
    assert_eq!((s.count(READ), s.count(RUNS)), (2, 0));
    assert_eq!(s.sleeps(), ["sleep 30"]);
}

#[test]
fn a_pr_the_queue_merged_by_the_first_read_is_a_merge() {
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
}

#[test]
fn a_read_that_fails_is_read_again_and_one_that_keeps_failing_is_no_failed_landing() {
    let s = Script::new();
    enqueues(&s);
    s.on(
        READ,
        1,
        "",
        "GraphQL: API rate limit exceeded for user ID 1.\n",
    );
    s.ok(READ, &answer(IN_QUEUE));
    assert_eq!(queued(), HELD);
    let s = Script::new();
    enqueues(&s);
    s.on(READ, 1, "", "HTTP 401: Bad credentials\n");
    // the enqueue took, so a rate limit past it leaves the PR to dispatch's read
    assert_eq!(queued(), HELD);
    assert_eq!(s.count(READ), 5);
}

/// An armed PR GitHub does not queue has an unmet requirement: no landing, so the run disarms it (ar-11115).
#[test]
fn an_armed_pr_that_never_enters_the_queue_or_a_closed_one_is_exit_1() {
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[ARMED]);
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("GitHub reads it out of the queue"), "{line}");
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[r#"{"state":"CLOSED"}"#]);
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(
        line.starts_with("#42 was closed while in main's merge queue"),
        "{line}"
    );
}

#[test]
fn a_merge_commit_or_a_fork_head_is_never_enqueued_and_runs_no_gh() {
    let s = Script::new();
    let (rc, line) = merge_of(&["--queue", "--method", "--merge"]);
    assert_eq!(rc, 1);
    assert!(line
        .starts_with("#42 must land as a merge commit, and main's merge queue squashes every PR"));
    let (rc, line) = merge_of(&["--queue", "--cross"]);
    assert_eq!(rc, 1);
    assert!(line.starts_with(
        "#42's head is on a fork, and the merge queue would run its code on the home pool"
    ));
    assert!(s.log().is_empty());
}

#[test]
fn negative_control_no_queue_or_admin_merges_directly_with_no_auto_and_no_queue_read() {
    let s = Script::new();
    s.ok("gh pr merge", "");
    assert_eq!(merge_of(&[]), (0, String::new()));
    assert_eq!(merge_of(&["--admin"]), (0, String::new()));
    assert_eq!(
        s.log(),
        [
            format!("gh pr merge 42 --squash --match-head-commit {HEAD}"),
            format!("gh pr merge 42 --squash --admin --match-head-commit {HEAD}"),
        ]
    );
}

/// gh's error for a direct merge GitHub refused since the base moved under it.
const BASE_MOVED_ERR: &str =
    "GraphQL: Base branch was modified. Review and try the merge again. (mergePullRequest)\n";

#[test]
fn a_direct_merge_refused_since_the_base_moved_is_tried_once_more_at_the_same_head() {
    let s = Script::new();
    s.on("gh pr merge", 1, "", BASE_MOVED_ERR);
    s.ok("gh pr merge", "");
    assert_eq!(merge_of(&[]), (0, String::new()));
    let call = format!("gh pr merge 42 --squash --match-head-commit {HEAD}");
    assert_eq!((s.count("gh pr merge"), s.count(&call)), (2, 2));
    assert_eq!(s.sleeps(), ["sleep 5"]);
}

#[test]
fn a_base_that_moved_under_both_tries_is_a_failed_merge() {
    let s = Script::new();
    s.on("gh pr merge", 1, "", BASE_MOVED_ERR);
    assert_eq!(merge_of(&[]), (NO_ANSWER, String::new()));
    assert_eq!(s.count("gh pr merge"), 2);
}

#[test]
fn negative_control_a_merge_refused_for_another_reason_is_not_tried_again() {
    for why in [
        "GraphQL: Pull request is not mergeable (mergePullRequest)\n",
        "GraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)\n",
    ] {
        let s = Script::new();
        s.on("gh pr merge", 1, "", why);
        assert_eq!(merge_of(&[]), (NO_ANSWER, String::new()));
        assert_eq!(s.count("gh pr merge"), 1);
        assert!(s.sleeps().is_empty());
    }
}

/// ar-10351, ar-10224: GitHub never enqueues a CONFLICTING PR, though its auto-merge stays set.
#[test]
fn a_conflicting_pr_with_auto_merge_set_exits_3_saying_merge_main_in_and_reads_no_run() {
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[CONFLICTING]);
    let (rc, line) = queued();
    assert_eq!(rc, 3);
    assert!(line.starts_with("#42 never entered main's merge queue: its head conflicts with main (mergeable CONFLICTING)"), "{line}");
    assert!(line.contains("merge origin/main in"));
    assert_eq!(s.count(RUNS), 0);
}

/// ar-12031: dispatch and lander sessions enqueued #7302, #7283, #7286 and #7325 again at a head the queue had
/// removed on failed checks, three merge_group runs each failing the same tests and restarting the entries behind.
#[test]
fn a_head_the_queue_removed_on_failed_checks_since_its_push_is_not_enqueued_again() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(
        JOBS,
        &jobs(&[("shell tests (unit, 3)", "failure", "Run tests")]),
    );
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.starts_with("#42 left main's merge queue on failed checks at this head (01234567, removed at 2026-12-15T00:30:00Z; run 9, failed: shell tests (unit, 3)): enqueued again it tests the same code"), "{line}");
    assert_eq!(s.count("gh pr merge"), 0);
    assert!(s
        .log()
        .iter()
        .any(|l| l.starts_with("gh run view 9 ") && l.contains(".jobs")));
}

/// Every workflow on merge_group runs per entry: a passed skill-lint run newer than the failed tests run is no excuse.
#[test]
fn a_removal_is_refused_on_any_of_its_entrys_runs_not_only_the_newest() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    let runs = r#"[{"databaseId":12,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"completed","conclusion":"success","createdAt":"2026-12-15T00:02:00Z"},{"databaseId":11,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"completed","conclusion":"failure","createdAt":"2026-12-15T00:01:00Z"},{"databaseId":10,"headBranch":"gh-readonly-queue/main/pr-42-aaaa","status":"completed","conclusion":"failure","createdAt":"2026-12-14T23:00:00Z"}]"#;
    s.ok(RUNS, runs);
    s.ok(
        "gh run view 11 ",
        &jobs(&[("shard (unit, 7)", "failure", "Run tests")]),
    );
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(
        line.contains("; run 11, failed: shard (unit, 7))"),
        "{line}"
    );
    assert_eq!(
        s.count(JOBS),
        1,
        "the passed run and the run before the push are not read"
    );
}

/// A shard that ran out its deadline is a red of the code, never the runner's (docs/ci.md).
#[test]
fn a_timed_out_job_is_read_as_red_not_infra() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(
        JOBS,
        &jobs(&[("shard (integ, 2)", "timed_out", "Run tests")]),
    );
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("run 9, failed: shard (integ, 2)"), "{line}");
}

/// ar-12081: #7345 run 52595474957, job 162749126405 failed at checkout (a GitHub fetch stall), so it is no red of the
/// code and the head gets its one more enqueue; a job that failed past checkout in the same run still refuses.
#[test]
fn a_job_that_failed_at_checkout_is_no_code_red_ar_12081() {
    let stalled = [
        (
            "shell tests (unit, 3)",
            "failure",
            "Run actions/checkout@v4",
        ),
        ("lint", "failure", "Checkout code"),
    ];
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(JOBS, &jobs(&stalled));
    s.ok("gh pr merge", "");
    reads(&s, &[IN_QUEUE]);
    assert_eq!(queued(), HELD);
    assert_eq!(s.count("gh pr merge"), 1);

    let mixed = [stalled[0], ("shard (unit, 7)", "failure", "Run tests")];
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(JOBS, &jobs(&mixed));
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("run 9, failed: shard (unit, 7))"), "{line}");
}

/// The merge_group run of one entry at the head, then that of a second entry, each (id, conclusion).
fn two_entries(first: (&str, &str), second: (&str, &str)) -> String {
    let run = |id: &str, branch: &str, concl: &str, at: &str| {
        format!(
            r#"{{"databaseId":{id},"headBranch":"gh-readonly-queue/main/pr-42-{branch}","status":"completed","conclusion":"{concl}","createdAt":"{at}"}}"#
        )
    };
    format!(
        "[{},{}]",
        run(first.0, "aaaa", first.1, "2026-12-15T00:10:00Z"),
        run(second.0, "bbbb", second.1, "2026-12-15T01:10:00Z")
    )
}

fn removed_twice(s: &Script) {
    s.ok(
        PRIOR,
        &prior(
            &ejected(&["2026-12-15T00:30:00Z", "2026-12-15T01:30:00Z"]),
            PUSHED,
        ),
    );
}

/// Removed twice: run 11's entry only cancelled (a queue restart), then run 12's with its one job JOB.
fn cancelled_then(s: &Script, job: (&str, &str, &str)) {
    removed_twice(s);
    s.ok(RUNS, &two_entries(("11", "cancelled"), ("12", "failure")));
    s.ok(
        "gh run view 11 ",
        &jobs(&[("lint", "cancelled", "Run lint")]),
    );
    s.ok("gh run view 12 ", &jobs(&[job]));
}

/// ar-13119: #7971 was removed twice at one head, run 53055456691 cancelled by a queue restart and run 53056911619
/// stopped at checkout, and refused on the count alone, so a green PR needed a no-op merge-up to be queued again.
#[test]
fn two_removals_only_cancelled_or_stopped_at_checkout_enqueue_once_more_ar_13119() {
    let s = Script::new();
    cancelled_then(&s, ("lint", "failure", "Run actions/checkout@v4"));
    s.ok("gh pr merge", "");
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
    assert_eq!(s.count("gh pr merge"), 1);
}

#[test]
fn negative_control_two_removals_stopped_at_checkout_or_one_red_are_refused() {
    let stall = jobs(&[("lint", "failure", "Run actions/checkout@v4")]);
    let s = Script::new();
    removed_twice(&s);
    s.ok(RUNS, &two_entries(("11", "failure"), ("12", "failure")));
    s.ok(JOBS, &stall);
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("(01234567, removed 2 times, last at 2026-12-15T01:30:00Z; 2 queue entries stopped at checkout (runs 11, 12)"), "{line}");
    assert_eq!(s.count("gh pr merge"), 0);

    let s = Script::new();
    cancelled_then(&s, ("shard (unit, 7)", "failure", "Run tests"));
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("run 12, failed: shard (unit, 7))"), "{line}");
    assert_eq!(s.count("gh pr merge"), 0);
}

/// A run that itself concluded cancelled is a queue restart, so it never holds the head.
#[test]
fn one_removal_whose_run_failed_no_job_enqueues_once_more() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, &runs("completed", "cancelled"));
    s.ok(JOBS, "[]");
    s.ok("gh pr merge", "");
    reads(&s, &[IN_QUEUE]);
    assert_eq!(queued(), HELD);
    assert_eq!(s.count("gh pr merge"), 1);
}

/// #7747: the newest 200 runs of the repo no longer held its own, so a removal judged hours later read as not found.
#[test]
fn a_removals_runs_are_listed_from_its_entry_to_the_last_removal() {
    let at = ["2026-12-17T00:30:00Z", "2026-12-17T02:30:00Z"];
    // Queued two days after the push, twice; an entry before the push is another head's. With none named: the push.
    let added = r#""added":{"nodes":[{"createdAt":"2026-12-14T20:00:00Z"},{"createdAt":"2026-12-17T00:00:30Z"},{"createdAt":"2026-12-17T02:00:00Z"}]},"timelineItems""#;
    let named = ejected(&at).replace(r#""timelineItems""#, added);
    for (pull, from) in [
        (named, "2026-12-17T00:00:30Z"),
        (ejected(&at), "2026-12-15T00:00:00Z"),
    ] {
        runs_listed_from(&pull, from);
    }
}

/// The run list read for PULL starts at FROM.
fn runs_listed_from(pull: &str, from: &str) {
    let s = Script::new();
    s.ok(PRIOR, &prior(pull, PUSHED));
    s.ok(
        RUNS,
        &runs("completed", "failure").replace("2026-12-15", "2026-12-17"),
    );
    s.ok(JOBS, &jobs(&[("lint", "failure", "Run lint")]));
    assert_eq!(queued().0, 1);
    let window = format!("--created {from}..2026-12-17T02:30:00Z --limit 1000 ");
    assert!(
        s.log()
            .iter()
            .any(|l| l.starts_with(RUNS) && l.contains(&window)),
        "{:?}",
        s.log()
    );
}

/// A list as long as the read's limit may leave out a red run, so it clears nothing.
#[test]
fn a_run_list_at_its_limit_is_refused() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    let run = r#"{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","conclusion":"cancelled","createdAt":"2026-12-15T00:02:00Z"}"#;
    s.ok(RUNS, &format!("[{}]", vec![run; 1000].join(",")));
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(
        line.contains("its merge_group runs among 1000 or more since it was queued"),
        "{line}"
    );
    assert_eq!(s.count("gh pr merge"), 0);
}

#[test]
fn a_removal_whose_merge_group_run_is_not_found_is_refused_naming_that() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&["2026-12-15T00:30:00Z"]), PUSHED));
    s.ok(RUNS, "[]");
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(
        line.contains("removed at 2026-12-15T00:30:00Z, its merge_group runs not found"),
        "{line}"
    );
    assert_eq!(s.count("gh pr merge"), 0);
}

#[test]
fn negative_control_a_removal_before_the_heads_push_or_on_another_reason_enqueues() {
    let before = ejected(&["2026-12-14T23:59:59Z"]);
    let conflict = r#"{"isInMergeQueue":false,"timelineItems":{"nodes":[{"reason":"merge_conflict","createdAt":"2026-12-15T00:30:00Z"},{"reason":"manual","createdAt":"2026-12-15T00:40:00Z"}]}}"#;
    for pull in [before.as_str(), conflict] {
        let s = Script::new();
        s.ok(PRIOR, &prior(pull, PUSHED));
        s.ok("gh pr merge", "");
        reads(&s, &[IN_QUEUE]);
        assert_eq!(queued(), HELD, "{pull}");
        assert_eq!(s.count(RUNS), 0);
    }
}

#[test]
fn negative_control_a_pr_already_in_the_queue_is_not_refused() {
    let s = Script::new();
    let pull = r#"{"isInMergeQueue":true,"timelineItems":{"nodes":[{"reason":"failed_checks","createdAt":"2026-12-15T00:30:00Z"},{"reason":"failed_checks","createdAt":"2026-12-15T01:30:00Z"}]}}"#;
    s.ok(PRIOR, &prior(pull, PUSHED));
    s.ok("gh pr merge", "");
    reads(&s, &[IN_QUEUE]);
    assert_eq!(queued(), HELD);
}

/// With no check suite on the head yet its commit date stands in for the push.
#[test]
fn a_head_with_no_check_suite_reads_its_push_from_its_commit_date() {
    let s = Script::new();
    let commit = r#"{"committedDate":"2026-12-15T00:00:00Z","checkSuites":{"nodes":[]}}"#;
    s.ok(
        PRIOR,
        &prior(
            &ejected(&[
                "2026-12-14T23:00:00Z",
                "2026-12-15T00:30:00Z",
                "2026-12-15T01:30:00Z",
            ]),
            commit,
        ),
    );
    s.ok(RUNS, &two_entries(("11", "failure"), ("12", "failure")));
    s.ok(JOBS, &jobs(&[("shard (unit, 7)", "failure", "Run tests")]));
    let (rc, line) = queued();
    assert_eq!(rc, 1);
    assert!(line.contains("(01234567, removed 2 times, last at 2026-12-15T01:30:00Z; run 11, failed: shard (unit, 7); run 12, failed: shard (unit, 7))"), "{line}");
    assert_eq!(s.count("gh pr merge"), 0);
}

#[test]
fn a_prior_read_that_fails_enqueues_saying_so() {
    let s = Script::new();
    s.on(PRIOR, 1, "", "HTTP 502: Bad Gateway\n");
    s.ok("gh pr merge", "");
    reads(&s, &[IN_QUEUE]);
    assert_eq!(queued(), HELD);
    assert_eq!(s.count("gh pr merge"), 1);
}

const DEQUEUE_WRITE: &str = "{ dequeuePullRequest(";
const DISARM_WRITE: &str = "{ disablePullRequestAutoMerge(";
const JUMP_WRITE: &str = "{ enqueuePullRequest(";

/// #42 open: in the queue at POSITION (0 for out of it), by a jump or not, armed or not.
fn place(position: u32, jump: bool, armed: bool) -> String {
    let queued = position > 0;
    let at = if queued {
        format!(r#"{{"jump":{jump},"position":{position}}}"#)
    } else {
        "null".into()
    };
    let auto = if armed {
        r#"{"enabledAt":"x"}"#
    } else {
        "null"
    };
    format!(
        r#"{{"id":"PR_kw42","state":"OPEN","isInMergeQueue":{queued},"mergeQueueEntry":{at},"autoMergeRequest":{auto}}}"#
    )
}

/// An urgent item's enqueue of a head no removal holds, its entry reads answering PLACES.
fn first(places: &[String]) -> (Script, i32) {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&[]), PUSHED));
    let places: Vec<&str> = places.iter().map(String::as_str).collect();
    reads(&s, &places);
    s.ok(DEQUEUE_WRITE, "{}").ok(DISARM_WRITE, "{}");
    s.ok(JUMP_WRITE, "{}");
    let end = merge_of(&["--queue", "--first"]).0;
    (s, end)
}

#[test]
fn an_urgent_pr_enters_the_queue_by_a_jump_pinned_to_its_head_and_never_by_auto() {
    let (s, rc) = first(&[place(0, false, false), place(1, true, false)]);
    assert_eq!(rc, QUEUED);
    let pinned = format!("pullRequestId: $id, jump: true, expectedHeadOid: \"{HEAD}\"");
    assert_eq!(s.count(&pinned), 1, "{:?}", s.log());
    assert_eq!(s.count("gh pr merge") + s.count(DEQUEUE_WRITE), 0);
}

#[test]
fn an_urgent_pr_queued_behind_others_is_taken_out_and_put_back_first() {
    let (s, rc) = first(&[place(26, false, true), place(1, true, false)]);
    assert_eq!(rc, QUEUED);
    let log = s.log();
    let at = |w: &str| log.iter().position(|l| l.contains(w)).expect(w);
    assert!(at(DEQUEUE_WRITE) < at(DISARM_WRITE) && at(DISARM_WRITE) < at(JUMP_WRITE));
}

/// Each move restarts the builds in flight, so a re-run moves nothing.
#[test]
fn negative_control_a_pr_that_jumped_or_has_none_ahead_is_not_moved_again() {
    for at in [place(3, true, false), place(1, false, false)] {
        let (s, rc) = first(&[at]);
        assert_eq!(rc, QUEUED);
        assert_eq!(s.count("mutation"), 0, "{:?}", s.log());
    }
}

#[test]
fn a_pr_whose_jump_github_refuses_is_queued_as_any_other() {
    // taken out of the line, or armed on a required check that is pending
    for was in [place(26, false, false), place(0, false, true)] {
        let s = Script::new();
        enqueues(&s);
        reads(&s, &[&was, &place(27, false, true)]);
        s.ok(DEQUEUE_WRITE, "{}").ok(DISARM_WRITE, "{}");
        s.on(JUMP_WRITE, 1, "", "GraphQL: required status checks\n");
        assert_eq!(merge_of(&["--queue", "--first"]), HELD);
        let log = s.log();
        let at = |w: &str| log.iter().position(|l| l.contains(w)).expect(w);
        assert!(at(JUMP_WRITE) < at("gh pr merge 42 --squash --auto"));
    }
}

/// The queue is merging it already, say: the landing ends on where the PR stands.
#[test]
fn a_pr_github_will_not_take_out_keeps_its_place() {
    let s = Script::new();
    s.ok(PRIOR, &prior(&ejected(&[]), PUSHED));
    reads(&s, &[&place(2, false, false)]);
    s.on(DEQUEUE_WRITE, 1, "", "GraphQL: entry is locked\n");
    assert_eq!(merge_of(&["--queue", "--first"]), HELD);
    assert_eq!(s.count(JUMP_WRITE), 0);
}

/// A head the queue dropped red stays where it is, out: urgent skips the line, never the gates.
#[test]
fn an_urgent_head_the_queue_removed_on_failed_checks_is_not_enqueued() {
    let s = Script::new();
    removed_twice(&s);
    s.ok(RUNS, &two_entries(("11", "failure"), ("12", "failure")));
    s.ok(JOBS, &jobs(&[("shard (unit, 7)", "failure", "Run tests")]));
    let (rc, line) = merge_of(&["--queue", "--first"]);
    assert_eq!(rc, 1);
    assert!(line.contains("run 12, failed: shard (unit, 7))"), "{line}");
    assert_eq!(s.count("mutation"), 0);
}

/// Where dispatch reads #42 to stand, its head's prior read answering PULL.
fn stands(s: &Script, pull: &str) -> Result<Standing, String> {
    s.ok(PRIOR, &prior(pull, PUSHED));
    standing("o/r#42", HEAD)
}

#[test]
fn a_queued_or_armed_pr_stands_queued_and_one_out_of_the_queue_free() {
    for (pull, at) in [
        (
            r#"{"state":"OPEN","isInMergeQueue":true}"#,
            Standing::Queued,
        ),
        (
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"x"}}"#,
            Standing::Queued,
        ),
        (
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null}"#,
            Standing::Free,
        ),
        (
            r#"{"state":"MERGED","isInMergeQueue":false}"#,
            Standing::Free,
        ),
    ] {
        let s = Script::new();
        assert_eq!(stands(&s, pull), Ok(at), "{pull}");
        assert_eq!(s.count(RUNS), 0);
    }
}

/// ar-12804: a person's removal is a hold; one before the head's push, or one a failed check followed, is not.
#[test]
fn a_removal_by_hand_since_the_push_stands_by_hand_naming_who() {
    let removal = |reason: &str, at: &str| {
        format!(r#"{{"reason":"{reason}","createdAt":"{at}","actor":{{"login":"kb"}}}}"#)
    };
    let out = |events: &[String]| {
        format!(
            r#"{{"state":"OPEN","baseRefName":"main","isInMergeQueue":false,"timelineItems":{{"nodes":[{}]}}}}"#,
            events.join(",")
        )
    };
    let s = Script::new();
    let hand = removal("MANUAL", "2026-12-15T00:30:00Z");
    assert_eq!(
        stands(&s, &out(std::slice::from_ref(&hand))),
        Ok(Standing::ByHand("kb".into()))
    );
    let s = Script::new();
    let old = removal("manual", "2026-12-14T23:00:00Z");
    assert_eq!(stands(&s, &out(&[old])), Ok(Standing::Free));
    let s = Script::new();
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(JOBS, &jobs(&[("unit", "failure", "Run tests")]));
    let red = removal("failed_checks", "2026-12-15T00:40:00Z");
    assert!(matches!(
        stands(&s, &out(&[hand, red])),
        Ok(Standing::Red(_))
    ));
}

/// The PR's own checks stay green, so this is all that tells dispatch to fix it and not to land it again.
#[test]
fn a_head_dropped_on_failed_checks_stands_red_and_one_the_runner_failed_stands_free() {
    let s = Script::new();
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(JOBS, &jobs(&[("unit", "failure", "Run tests")]));
    match stands(&s, &ejected(&["2026-12-15T00:30:00Z"])) {
        Ok(Standing::Red(line)) => assert!(line.contains("run 9, failed: unit"), "{line}"),
        other => panic!("{other:?}"),
    }
    let s = Script::new();
    s.ok(RUNS, &runs("completed", "cancelled"));
    s.ok(JOBS, "[]");
    assert_eq!(
        stands(&s, &ejected(&["2026-12-15T00:30:00Z"])),
        Ok(Standing::Free)
    );
    // ar-13119: #7971's two removals, a queue restart and a checkout stall, are no red for dispatch to fix.
    let s = Script::new();
    cancelled_then(&s, ("lint", "failure", "Run actions/checkout@v4"));
    assert_eq!(standing("o/r#42", HEAD), Ok(Standing::Free));
}

#[test]
fn a_standing_that_cannot_be_read_is_an_error_never_free() {
    let s = Script::new();
    s.on(PRIOR, 1, "", "HTTP 502\n");
    assert_eq!(standing("o/r#42", HEAD), Err("HTTP 502".into()));
    let s = Script::new();
    s.ok(PRIOR, "null");
    assert!(standing("o/r#42", HEAD).is_err());
}

/// A run list gh could not read is no red of the code: dispatch waits a pass, and spends no fix try on it.
#[test]
fn a_dropped_head_whose_runs_cannot_be_read_is_an_error_never_red() {
    let s = Script::new();
    s.on(RUNS, 1, "", "HTTP 502\n");
    assert!(stands(&s, &ejected(&["2026-12-15T00:30:00Z"])).is_err());
    let s = Script::new();
    s.ok(RUNS, &runs("completed", "failure"));
    s.on(JOBS, 1, "", "HTTP 502\n");
    assert!(stands(&s, &ejected(&["2026-12-15T00:30:00Z"])).is_err());
}
