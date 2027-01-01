//! The merge and its merge queue wait on scripted gh: the enqueue, the direct merges, and the verdict the wait reads off
//! GitHub's answers. These were agent_land_merge_queue.bats cases; the wait's logic on a scripted World is `tests`.

use super::*;
use fleet_base::test_util::calls::Script;

pub(crate) const HEAD: &str = "0123456789abcdef";
/// The wait's read (WAIT_QUERY), apart from the entry read of a dequeue or a disarm.
const READ: &str = "state mergeable isInMergeQueue";
const RUNS: &str = "gh run list";
const JOBS: &str = "gh run view";
/// The enqueue's time, 2026-12-15T00:02:00Z, so removal events from 2026-12-15T00:00:00Z on are this entry's.
const SINCE: &str = "1797292920";

/// A GraphQL answer naming the PR as PULL.
pub(super) fn answer(pull: &str) -> String {
    format!(r#"{{"data":{{"repository":{{"pullRequest":{pull}}}}}}}"#)
}

const IN_QUEUE: &str = r#"{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"timelineItems":{"nodes":[]}}"#;
const MERGED: &str = r#"{"state":"MERGED"}"#;
/// Out of the queue with no removal event: the gap before isInMergeQueue reads the enqueue, or a PR that never entered.
const GONE: &str = r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[]}}"#;
const CONFLICTING: &str = r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"mergeable":"CONFLICTING","timelineItems":{"nodes":[]}}"#;

/// Out of the queue by a removal event: REASON and CREATED as JSON (null for none), by Kblack0610.
fn removed(reason: &str, created: &str) -> String {
    format!(
        r#"{{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{{"nodes":[{{"reason":{reason},"createdAt":{created},"actor":{{"login":"Kblack0610"}}}}]}}}}"#
    )
}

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
        r#"{{"isInMergeQueue":false,"timelineItems":{{"nodes":[{}]}}}}"#,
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

/// The merge of #42 (o/r) at HEAD onto main, squashed, a poll of 30s and a wait of WAIT seconds, as the switches in
/// EXTRA ask (`--method M`, the last one counting, `--queue`, `--cross`, `--admin`, `--since N`, `--item X`).
fn merge_of(wait: &str, extra: &[&str]) -> (i32, String) {
    let at = |flag: &str| extra.iter().rposition(|a| *a == flag).map(|i| extra[i + 1]);
    let on = |flag: &str| extra.contains(&flag);
    let m = Merge {
        method: at("--method").unwrap_or("--squash"),
        base: "main",
        queue: on("--queue"),
        cross: on("--cross"),
        admin: on("--admin"),
        since: at("--since").map(|n| n.parse().unwrap()),
        wait: wait.parse().unwrap(),
        poll: 30,
        item: at("--item").unwrap_or(""),
        busy: 75,
        tries: 2,
        handoff: None,
    };
    let pr = Pr::new(["42", "", "", "o/r#42"]);
    merge(&pr, HEAD, &m)
}

/// A queued merge that waits up to an hour, enqueued at SINCE.
fn queued() -> (i32, String) {
    merge_of("3600", &["--queue", "--since", SINCE])
}

#[test]
fn a_queue_base_enqueues_the_pr_pinned_to_head_with_auto_and_waits_one_read_a_poll_for_merged() {
    let s = Script::new();
    enqueues(&s);
    // one read in the gap before isInMergeQueue shows the enqueue is no removal
    reads(&s, &[IN_QUEUE, GONE, IN_QUEUE, MERGED]);
    assert_eq!(queued(), (0, String::new()));
    let log = s.log();
    assert!(log[0].contains(PRIOR), "{}", log[0]);
    assert_eq!(
        log[1],
        format!("gh pr merge 42 --squash --auto --match-head-commit {HEAD}")
    );
    assert_eq!(s.count(READ), 4);
    assert_eq!(s.sleeps(), ["sleep 30"; 3]);
    assert_eq!(s.count(RUNS), 0);
}

#[test]
fn a_removed_pr_fails_naming_the_reason_and_its_merge_group_runs_failed_jobs() {
    let s = Script::new();
    enqueues(&s);
    let red = removed(r#""failed status checks""#, "null");
    reads(&s, &[IN_QUEUE, &red, &red]);
    s.ok(RUNS, &runs("completed", "failure"));
    s.ok(JOBS, "fast (unit, 3)\n");
    assert_eq!(queued(), (1, "#42 left main's merge queue unmerged (failed status checks; run 9, failed: fast (unit, 3)): fix the red on the PR (fix-ci), push, then re-run".into()));
    assert!(s.log().iter().any(|l| l.starts_with("gh run view 9 ")));
}

#[test]
fn a_merge_commit_or_a_fork_head_is_never_enqueued_and_runs_no_gh() {
    let s = Script::new();
    let (rc, line) = merge_of("3600", &["--queue", "--method", "--merge"]);
    assert_eq!(rc, 1);
    assert!(line
        .starts_with("#42 must land as a merge commit, and main's merge queue squashes every PR"));
    let (rc, line) = merge_of("3600", &["--queue", "--cross"]);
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
    assert_eq!(merge_of("3600", &[]), (0, String::new()));
    assert_eq!(merge_of("3600", &["--admin"]), (0, String::new()));
    assert_eq!(
        s.log(),
        [
            format!("gh pr merge 42 --squash --match-head-commit {HEAD}"),
            format!("gh pr merge 42 --squash --admin --match-head-commit {HEAD}"),
        ]
    );
}

#[test]
fn a_pr_github_cleared_with_no_removal_event_and_no_run_never_entered_and_reads_no_jobs() {
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[GONE]);
    s.ok(RUNS, "[]");
    assert_eq!(queued(), (1, "#42 never entered main's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run (a conflict with main or an unmet requirement); merge main in, push, then re-run".into()));
    assert_eq!(s.count(JOBS), 0);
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

/// #5743.
#[test]
fn a_merge_conflict_removal_exits_3_saying_merge_origin_main_in_never_fix_the_red() {
    let s = Script::new();
    enqueues(&s);
    let conflict = removed(r#""merge_conflict""#, r#""2026-12-15T00:03:00Z""#);
    reads(&s, &[IN_QUEUE, &conflict]);
    let (rc, line) = queued();
    assert_eq!(rc, 3);
    assert!(line.contains("merge origin/main in"), "{line}");
    assert!(!line.contains("fix the red on the PR"));
    assert_eq!(s.count(RUNS), 0);
}

#[test]
fn negative_control_no_reason_or_an_event_before_the_enqueue_still_names_the_runs_failed_jobs() {
    for (event, why) in [
        (removed("null", "null"), "no reason given"),
        (
            removed(r#""failed status checks""#, r#""2026-12-01T00:00:00Z""#),
            "no removal event since the enqueue",
        ),
    ] {
        let s = Script::new();
        enqueues(&s);
        reads(&s, &[&event]);
        s.ok(RUNS, &runs("completed", "failure"));
        s.ok(JOBS, "gate");
        let (rc, line) = queued();
        assert_eq!(rc, 1);
        assert_eq!(line, format!("#42 left main's merge queue unmerged ({why}; run 9, failed: gate): fix the red on the PR (fix-ci), push, then re-run"));
    }
}

/// A queued merge whose entry a person removed while run 9 read STATUS and CONCLUSION, its jobs read answering JOBS.
fn by_hand(status: &str, conclusion: &str, jobs: &[(i32, &str, &str)]) -> (Script, (i32, String)) {
    let s = Script::new();
    enqueues(&s);
    let manual = removed(r#""manual""#, r#""2026-12-15T00:03:00Z""#);
    reads(&s, &[IN_QUEUE, &manual]);
    s.ok(RUNS, &runs(status, conclusion));
    for (rc, out, err) in jobs {
        s.on(JOBS, *rc, out, err);
    }
    let got = queued();
    (s, got)
}

/// #5415, run 48902357635: the queue was emptied by hand while its run was queued.
#[test]
fn a_manual_removal_of_a_run_still_queued_or_cancelled_with_no_failed_job_is_removed_by_hand() {
    for (status, conclusion, state) in [
        ("queued", "", "run 9 still queued"),
        ("completed", "cancelled", "run 9 ended cancelled"),
    ] {
        let (_s, got) = by_hand(status, conclusion, &[(0, "", "")]);
        assert_eq!(got, (7, format!("#42 was removed from main's merge queue by hand (manual, by Kblack0610; {state}): no red to fix; re-run agent-land once main's queue should take it again")));
    }
}

#[test]
fn negative_control_a_manual_removal_of_a_failed_run_or_one_with_a_failed_job_is_that_red() {
    for (status, conclusion) in [("completed", "failure"), ("in_progress", "")] {
        let (_s, (rc, line)) = by_hand(status, conclusion, &[(0, "gate\n", "")]);
        assert_eq!(rc, 1);
        assert_eq!(line, "#42 left main's merge queue unmerged (manual; run 9, failed: gate): fix the red on the PR (fix-ci), push, then re-run");
    }
}

#[test]
fn a_manual_removals_jobs_read_lost_to_the_network_is_read_again_then_removed_by_hand() {
    let (s, (rc, line)) = by_hand(
        "queued",
        "",
        &[(1, "", "read: connection reset by peer\n"), (0, "", "")],
    );
    assert_eq!(rc, 7);
    assert!(
        line.contains("removed from main's merge queue by hand"),
        "{line}"
    );
    assert_eq!(s.count(JOBS), 2);
}

#[test]
fn a_manual_removals_jobs_read_that_fails_otherwise_names_the_failed_read_never_by_hand_or_a_red() {
    let (_s, (rc, line)) = by_hand("queued", "", &[(1, "", "HTTP 404: Not Found\n")]);
    assert_eq!(rc, 1);
    assert!(
        line.contains("its merge_group runs could not be read (run 9's jobs: HTTP 404: Not Found)"),
        "{line}"
    );
    assert!(!line.contains("by hand") && !line.contains("fix the red"));
}

/// ar-9118: the store computes SINCE itself, so an enqueue with no --since still reads an old event as an earlier
/// entry's.
#[test]
fn an_enqueue_with_no_since_reads_an_old_removal_event_as_an_earlier_entrys() {
    let s = Script::new();
    enqueues(&s);
    reads(
        &s,
        &[&removed(
            r#""failed status checks""#,
            r#""2020-01-01T00:00:00Z""#,
        )],
    );
    s.ok(RUNS, "[]");
    let (rc, line) = merge_of("3600", &["--queue"]);
    assert_eq!(rc, 1);
    assert!(
        line.starts_with("#42 never entered main's merge queue"),
        "{line}"
    );
}

#[test]
fn a_failed_run_list_read_names_gh_and_the_removal_reason_never_never_entered() {
    for (pull, why) in [
        (GONE.to_string(), "no removal event since the enqueue"),
        (
            removed(r#""failed status checks""#, "null"),
            "failed status checks",
        ),
    ] {
        let s = Script::new();
        enqueues(&s);
        reads(&s, &[&pull]);
        s.on(RUNS, 1, "", "HTTP 404: Not Found\n");
        let (rc, line) = queued();
        assert_eq!(rc, 1);
        assert!(line.starts_with(&format!("#42 is out of main's merge queue unmerged ({why}), and its merge_group runs could not be read (HTTP 404: Not Found)")), "{line}");
        assert_eq!(s.count(JOBS), 0);
    }
}

#[test]
fn negative_control_a_run_list_read_lost_to_the_network_is_read_again_and_the_wait_goes_on_to_merged(
) {
    let s = Script::new();
    enqueues(&s);
    reads(&s, &[IN_QUEUE, GONE, GONE, MERGED]);
    s.on(RUNS, 1, "", "read: connection reset by peer\n");
    assert_eq!(queued(), (0, String::new()));
    assert_eq!(s.count(RUNS), 1);
}

/// ar-10568: #6320 and #6339 failed their landings queued on a rate limited read.
#[test]
fn a_rate_limited_read_waits_a_poll_more_and_reads_again_to_merged() {
    let s = Script::new();
    enqueues(&s);
    s.on(
        READ,
        1,
        "",
        "GraphQL: API rate limit exceeded for user ID 1.\n",
    );
    s.ok(READ, &answer(MERGED));
    assert_eq!(queued(), (0, String::new()));
    assert_eq!(s.sleeps(), ["sleep 30", "sleep 30"]);
}

/// ar-11429: a wait that times out with the PR queued is the queue's stall, stamped on the item.
#[test]
fn a_wait_that_times_out_queued_stamps_the_items_queue_stall_with_its_head() {
    let s = Script::new();
    enqueues(&s);
    s.ok("agent-queue set", "");
    let got = merge_of("0", &["--queue", "--since", SINCE, "--item", "ship"]);
    assert_eq!(got, (1, "#42 is still in main's merge queue after 0s: re-run agent-land to wait again, or read its merge_group run".into()));
    assert_eq!(
        s.count(&format!("agent-queue set ship queue_stall={HEAD}")),
        1
    );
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
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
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
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
    assert_eq!(s.count("gh pr merge"), 1);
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
        reads(&s, &[MERGED]);
        assert_eq!(queued(), (0, String::new()), "{pull}");
        assert_eq!(s.count(RUNS), 0);
    }
}

#[test]
fn negative_control_a_pr_already_in_the_queue_is_not_refused() {
    let s = Script::new();
    let pull = r#"{"isInMergeQueue":true,"timelineItems":{"nodes":[{"reason":"failed_checks","createdAt":"2026-12-15T00:30:00Z"},{"reason":"failed_checks","createdAt":"2026-12-15T01:30:00Z"}]}}"#;
    s.ok(PRIOR, &prior(pull, PUSHED));
    s.ok("gh pr merge", "");
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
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
    reads(&s, &[MERGED]);
    assert_eq!(queued(), (0, String::new()));
    assert_eq!(s.count("gh pr merge"), 1);
}
