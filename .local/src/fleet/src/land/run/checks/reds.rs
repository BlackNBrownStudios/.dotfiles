//! The checks wait on a red: a failed check against a newer run of its workflow, a watch that ended with no check to
//! name, a failed read, and a watch that timed out, read by its rollup's conclusions. These were agent_land_checks.bats
//! cases.

use super::super::tests::{checkout, green, scripted};
use super::flow::{
    checks_failed, CANCELLED, HEAD_RUNS, LISTED, LOST_RUNNER, NEWER_RUNS, NO_ROLLUP, OPEN_COUNT,
    ROLLUP, STALE_READ, WATCH,
};
use crate::land::checks::TIMED_OUT;
use fleet_base::test_util::calls::Script;

/// The failed checks' names (after_red_watch).
const FAILED: &str = "--json name,bucket -q";
/// Whether every check reads skipping.
const SKIPPING: &str = "--json bucket -q";
/// A body edit re-runs Checks; a watch read seconds later still saw the old red (unity-core-playground#2492,
/// 2026-11-21, ar-3447).
const STALE: &str = r#"[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-21T15:05:34Z"}]"#;
/// The Item-line edit re-ran Checks while an earlier body edit's run was still cancelling: the re-run opened 28s before
/// the cancelled run's aggregate Checks failed, so only its run id says it is newer (unity-core-playground#3108, ar-2940).
const STALE_LINKED: &str = r#"[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-22T06:26:12Z","link":"https://github.com/o/r/actions/runs/44993658091/job/137120075783"}]"#;
const LOST: &str = "gh: Server Error (HTTP 502)\n";
const LIMITED: &str = "gh: API rate limit exceeded (HTTP 403)\n";

/// A watch that ends on a red Checks, whose failed checks read STALE, over the head's runs RUNS; ROLLUP is empty.
fn red_watch(s: &Script, stale: &str, runs: &str) {
    s.on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok(STALE_READ, stale).ok(FAILED, r#"["Checks"]"#);
    s.ok(NEWER_RUNS, runs).ok(ROLLUP, NO_ROLLUP);
}

/// A red the head's runs do not replace stops at checks naming it, after one watch.
fn red_stays(stale: &str, runs: &str) {
    let s = checkout();
    red_watch(&s, stale, runs);
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert_eq!(why, "Checks");
    assert_eq!(s.count(WATCH), 1);
}

#[test]
fn a_failed_check_with_a_run_of_its_workflow_and_event_created_after_it_waits_then_reads_its_green()
{
    let s = checkout();
    // startedAt is still zero on the queued run, so its createdAt dates it
    red_watch(
        &s,
        STALE,
        r#"[{"status":"queued","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-21T15:32:03Z","startedAt":"0001-01-01T00:00:00Z"}]"#,
    );
    green(&s);
    assert_eq!(scripted(&s, "").wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
    assert_eq!(s.sleeps(), ["sleep 60"]);
}

#[test]
fn a_failed_check_with_a_higher_id_run_of_its_workflow_opened_before_it_failed_waits_then_reads_its_green(
) {
    let s = checkout();
    red_watch(
        &s,
        STALE_LINKED,
        r#"[{"databaseId":44993676563,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:44Z","startedAt":"2026-11-22T06:25:44Z"}]"#,
    );
    green(&s);
    assert_eq!(scripted(&s, "").wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_failed_check_whose_only_open_run_of_its_event_is_the_one_its_link_names_stops_at_checks() {
    red_stays(
        STALE_LINKED,
        r#"[{"databaseId":44993658091,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:30Z","startedAt":"2026-11-22T06:25:30Z"},{"databaseId":44993700000,"status":"queued","workflowName":"Checks","event":"schedule","createdAt":"2026-11-22T06:25:50Z","startedAt":"2026-11-22T06:25:50Z"}]"#,
    );
}

#[test]
fn a_failed_check_with_no_actions_run_in_its_link_is_not_replaced_by_a_higher_id_run_created_before_it(
) {
    red_stays(
        r#"[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-22T06:26:12Z","link":""}]"#,
        r#"[{"databaseId":44993676563,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:44Z","startedAt":"2026-11-22T06:25:44Z"}]"#,
    );
}

#[test]
fn a_failed_check_whose_open_runs_are_its_own_another_events_or_another_workflows_stops_at_checks()
{
    red_stays(
        STALE,
        r#"[{"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-21T15:02:38Z","startedAt":"2026-11-21T15:02:38Z"},{"status":"queued","workflowName":"Checks","event":"schedule","createdAt":"2026-11-21T15:10:00Z","startedAt":"2026-11-21T15:10:00Z"},{"status":"queued","workflowName":"Tests","event":"pull_request","createdAt":"2026-11-21T15:32:03Z","startedAt":"2026-11-21T15:32:03Z"}]"#,
    );
}

#[test]
fn a_lost_read_of_the_runs_behind_a_failed_check_reads_again() {
    let s = checkout();
    s.on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok(STALE_READ, STALE).ok(FAILED, r#"["Checks"]"#);
    s.on(NEWER_RUNS, 1, "", LOST);
    green(&s);
    let mut l = scripted(&s, "");
    l.k.poll = 0;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
    assert_eq!(s.sleeps(), ["sleep 0"]);
}

#[test]
fn a_failed_read_of_the_runs_behind_a_failed_check_that_is_no_lost_connection_stops_at_checks() {
    let s = checkout();
    s.on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok(STALE_READ, STALE).ok(FAILED, r#"["Checks"]"#);
    s.on(NEWER_RUNS, 1, "", LIMITED);
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert_eq!(
        why,
        "Checks (reading the runs on the head: gh: API rate limit exceeded (HTTP 403))"
    );
}

#[test]
fn a_lost_read_of_the_checks_after_a_green_watch_reads_again() {
    let s = checkout();
    s.ok(WATCH, "");
    s.on(LISTED, 1, "", LOST).ok(LISTED, "[]");
    s.ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    l.k.poll = 0;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_failed_read_of_the_checks_after_a_green_watch_is_never_green() {
    let s = checkout();
    s.ok(WATCH, "").on(LISTED, 1, "", LIMITED);
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert_eq!(
        why,
        "reading the checks after the watch: gh: API rate limit exceeded (HTTP 403)"
    );
}

#[test]
fn a_watch_that_dies_on_a_403_with_no_check_named_stops_as_a_read_error_not_a_red_check_ar_2235() {
    let s = checkout();
    s.on(WATCH, 1, "gh: API rate limit exceeded (HTTP 403)\n", "");
    s.ok(FAILED, "").ok(SKIPPING, "false");
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert_eq!(
        why,
        "the watch ended with no failed check to name: gh: API rate limit exceeded (HTTP 403)"
    );
}

#[test]
fn only_skipping_checks_wait_while_a_run_is_open_then_read_green_ar_2485() {
    let s = checkout();
    s.on(WATCH, 1, "Run Checks\tthe slot refused\tskipping\n", "");
    s.ok(FAILED, "").ok(SKIPPING, "true").ok(OPEN_COUNT, "1");
    green(&s);
    assert_eq!(scripted(&s, "").wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
    assert_eq!(s.sleeps(), ["sleep 60"]);
}

#[test]
fn a_cancelled_check_whose_open_run_already_has_a_conclusion_is_no_newer_run_ar_4595() {
    let s = checkout();
    s.ok(WATCH, "").ok(LISTED, CANCELLED).ok(ROLLUP, NO_ROLLUP);
    s.ok(
        NEWER_RUNS,
        r#"[{"status":"in_progress","conclusion":"success","workflowName":"Checks"}]"#,
    );
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 1);
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with(
            "cancelled: Checks, and no run of its workflow is left on the head to replace it"
        ),
        "{why}"
    );
}

/// A rollup of one check, Checks (docs), at STATUS with CONCLUSION.
fn docs(status: &str, conclusion: &str) -> String {
    format!(
        r#"{{"statusCheckRollup":[{{"name":"Checks (docs)","workflowName":"Checks","status":"{status}","completedAt":"2026-11-22T10:00:00Z","conclusion":"{conclusion}","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}}]}}"#
    )
}

#[test]
fn a_watch_that_times_out_on_a_check_in_progress_with_conclusion_success_is_green_on_it_ar_4595() {
    let s = checkout();
    s.on(WATCH, TIMED_OUT, "", "");
    s.ok(ROLLUP, &docs("IN_PROGRESS", "SUCCESS"))
        .ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    l.k.watch_timeout = 45;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(ROLLUP), 1);
    // the watch is bounded by CHECKS_WATCH_TIMEOUT, well inside the whole wait
    let watched = s.log().into_iter().find(|c| c.contains(WATCH)).unwrap();
    assert!(watched.ends_with(" -- 45 60"), "{watched}");
}

/// A second agent's fail on the body alone: CI green, and the review status the verdict gate posted red (ar-12647).
const REVIEW_FAILED: &str = r#"{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"COMPLETED","conclusion":"SUCCESS"},{"context":"review","state":"FAILURE","description":"validate-a-01234567: [body 0123456789ab] no Removed: line"}]}"#;

#[test]
fn a_watch_red_only_on_the_review_status_reads_green_by_the_rollup_so_the_validate_gate_rules_ar_12647(
) {
    let s = checkout();
    s.on(WATCH, 1, "review\tfail\t0\n", "");
    s.ok(FAILED, r#"["review"]"#)
        .ok(ROLLUP, REVIEW_FAILED)
        .ok(HEAD_RUNS, "[]");
    assert_eq!(scripted(&s, "").wait_checks(), Ok(()));
    assert_eq!((s.count(WATCH), s.count(ROLLUP)), (1, 1));
}

#[test]
fn a_watch_red_on_a_check_and_the_review_status_names_the_check_alone_ar_12647() {
    let s = checkout();
    s.on(WATCH, 1, "Checks\tfail\t1m\nreview\tfail\t0\n", "");
    s.ok(STALE_READ, "[]").ok(FAILED, r#"["review","Checks"]"#);
    s.ok(ROLLUP, NO_ROLLUP);
    assert_eq!(checks_failed(scripted(&s, "").wait_checks()), "Checks");
}

#[test]
fn a_failed_check_read_that_is_no_name_list_stops_at_checks_never_green() {
    let s = checkout();
    s.on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok(FAILED, "Checks");
    assert_eq!(
        checks_failed(scripted(&s, "").wait_checks()),
        "reading the failed checks: not a name list: Checks"
    );
}

#[test]
fn a_watch_that_times_out_on_a_check_in_progress_with_conclusion_failure_stops_at_checks_naming_it_ar_4595(
) {
    let s = checkout();
    s.ok(LOST_RUNNER, "");
    s.on(WATCH, TIMED_OUT, "", "");
    s.ok(ROLLUP, &docs("IN_PROGRESS", "FAILURE"))
        .ok(NEWER_RUNS, "[]");
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert!(why.starts_with("Checks (docs)"), "{why}");
}

#[test]
fn a_red_read_after_a_watch_timeout_waits_on_a_newer_run_of_its_workflow_then_stops_once_none_is_left_ar_4595(
) {
    let s = checkout();
    s.ok(LOST_RUNNER, "");
    s.on(WATCH, TIMED_OUT, "", "");
    s.ok(ROLLUP, &docs("COMPLETED", "CANCELLED"));
    s.ok(
        NEWER_RUNS,
        r#"[{"status":"in_progress","workflowName":"Checks"}]"#,
    );
    s.ok(NEWER_RUNS, "[]");
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert!(why.starts_with("Checks (docs)"), "{why}");
    assert_eq!(s.count(WATCH), 2);
    assert_eq!(s.sleeps(), ["sleep 60"]);
}

#[test]
fn a_rollup_with_no_readable_verdict_after_a_watch_timeout_stops_at_checks_never_green_ar_4595() {
    let s = checkout();
    s.on(WATCH, TIMED_OUT, "", "").ok(ROLLUP, "not json");
    let why = checks_failed(scripted(&s, "").wait_checks());
    assert_eq!(
        why,
        "reading the rollup after the watch: it gave no verdict"
    );
}

/// A watch that lost its connection, as gh prints it.
const RESET: &str = "Post \"https://api.github.com/graphql\": read tcp 10.0.0.1:1->10.0.0.2:443: read: connection reset by peer\n";

#[test]
fn a_watch_that_loses_its_api_connection_watches_again_and_reads_its_green_binks_1531() {
    let s = Script::new();
    s.on(WATCH, 1, RESET, "").ok(FAILED, "");
    green(&s);
    let mut l = scripted(&s, "");
    l.k.poll = 0;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_watch_that_keeps_losing_its_api_connection_stops_at_checks_past_its_retries() {
    let s = Script::new();
    s.on(WATCH, 1, RESET, "").ok(FAILED, "");
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.net_tries) = (0, 5);
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with("lost the connection to the API 6 times"),
        "{why}"
    );
    assert_eq!(s.count(WATCH), 6);
}

#[test]
fn a_red_watch_whose_table_names_a_check_after_a_transport_error_stops_at_checks_not_retried() {
    let s = Script::new();
    s.on(WATCH, 1, "retry on HTTP 503\tfail\t1m\n", "");
    s.ok(STALE_READ, "[]")
        .ok(FAILED, r#"["retry on HTTP 503"]"#);
    s.ok(NEWER_RUNS, "[]").ok(ROLLUP, NO_ROLLUP);
    assert_eq!(
        checks_failed(scripted(&s, "").wait_checks()),
        "retry on HTTP 503"
    );
    assert_eq!(s.count(WATCH), 1);
}
