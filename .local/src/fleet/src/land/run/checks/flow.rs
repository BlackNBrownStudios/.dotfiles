//! The checks wait driven whole over a scripted forge (`test_util::calls`): the watch op, gh's check, run and rollup
//! reads, and each wait, read in order. These were agent_land_checks.bats cases, which ran the agent-land binary over
//! a gh stub on PATH for the same verdicts.

use super::super::tests::scripted;
use crate::land::checks::TIMED_OUT;
use crate::land::gate::Stop;
use crate::test_util::calls::Script;

/// The watch op (`pr-checks-watch`, `gh pr checks --watch` under a timeout).
pub(in crate::land::run) const WATCH: &str = "pr-checks-watch";
/// The check list read after a watch that ended green (after_watch).
pub(in crate::land::run) const LISTED: &str = "pr checks 42 --json name,bucket,workflow";
/// The head's runs, as the green hold reads them (head_runs).
pub(in crate::land::run) const HEAD_RUNS: &str = "attempt,startedAt,createdAt";
/// The head's runs, as a red or cancelled check's replacement is looked for (newer_runs).
pub(in crate::land::run) const NEWER_RUNS: &str = "event,createdAt,startedAt";
/// The count of open runs on the head while no check is reported (head_open_runs).
pub(in crate::land::run) const OPEN_COUNT: &str = "--json status,conclusion -q";
pub(in crate::land::run) const ROLLUP: &str = "pr view 42 --json statusCheckRollup";
/// ci-lost-runner, read for a red check's note; "" is a red no reboot cut.
/// The failed checks with their workflow, event, end and link (failed_or_replaced); it goes before LISTED, whose needle
/// it holds.
pub(in crate::land::run) const STALE_READ: &str = "completedAt,link";
pub(super) const LOST_RUNNER: &str = "ci-lost-runner";
pub(in crate::land::run) const NO_ROLLUP: &str = r#"{"statusCheckRollup":[]}"#;

pub(in crate::land::run) const CANCELLED: &str =
    r#"[{"name":"Checks","bucket":"cancel","workflow":"Checks"}]"#;
/// gh run rerun --failed, then agent-land a second later: the watch listed only the passed jobs, read green, and GitHub
/// refused the merge BLOCKED (dotfiles#3546, ar-6084).
const RERUN_GAP: &str = r#"[{"name":"shard weights","bucket":"pass","workflow":"shell tests"},{"name":"ui tier","bucket":"pass","workflow":"shell tests"}]"#;
/// A merge-up push opens its workflows' runs one by one: the watch listed only gate guard (#3671, ar-6328).
const GATE_GUARD_ONLY: &str = r#"[{"name":"gate guard","bucket":"pass","workflow":"gate guard"}]"#;
const GATE_LISTED: &str = r#"[{"name":"gate guard","bucket":"pass","workflow":"gate guard"},{"name":"gate","bucket":"pass","workflow":"shell tests"}]"#;
const REQUIRES_GATE: &str = "required yes\nrequired_names [\"gate\"]";
const TWIN_CANCELLED: &str = r#"[{"name":"fast tier (${{ matrix.tier }} ${{ matrix.shard }})","bucket":"cancel","workflow":"shell tests"}]"#;

/// A rollup entry: NAME of WORKFLOW ended CONCLUSION in job JOB of run RUN.
fn twin(name: &str, workflow: &str, conclusion: &str, run: u64, job: u64) -> String {
    format!(
        r#"{{"name":"{name}","workflowName":"{workflow}","status":"COMPLETED","conclusion":"{conclusion}","detailsUrl":"https://github.com/o/r/actions/runs/{run}/job/{job}"}}"#
    )
}

fn rollup(entries: &[String]) -> String {
    format!(r#"{{"statusCheckRollup":[{}]}}"#, entries.join(","))
}

fn template() -> String {
    twin(
        "fast tier (${{ matrix.tier }} ${{ matrix.shard }})",
        "shell tests",
        "CANCELLED",
        100,
        7,
    )
}

fn old_gate() -> String {
    twin("gate", "shell tests", "FAILURE", 100, 8)
}

fn new_gate() -> String {
    twin("gate", "shell tests", "SUCCESS", 101, 9)
}

fn new_fast() -> String {
    twin("fast tier (unit 1)", "shell tests", "SUCCESS", 101, 10)
}

/// The cause of a stop at the checks step; it panics on any other end.
pub(in crate::land::run) fn checks_failed(end: Result<(), Stop>) -> String {
    match end {
        Err(Stop::Fail("checks", why)) => why,
        other => panic!("not a stop at checks: {other:?}"),
    }
}

#[test]
fn no_checks_while_a_run_is_queued_waits_past_the_bound_a_minute_apart() {
    let s = Script::new();
    s.on(WATCH, 1, "no checks reported on the 'x' branch\n", "");
    for n in ["1", "1", "1", "0"] {
        s.ok(OPEN_COUNT, n);
    }
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 2);
    assert_eq!(l.wait_checks(), Ok(()));
    // 3 reads see a queued run (the bound never counts it), then 2 more see none
    assert_eq!(s.count(WATCH), 5);
    // a queued run is re-read a minute apart, not at the no-checks cadence (ar-1345)
    assert_eq!(s.sleeps(), ["sleep 60", "sleep 60", "sleep 60", "sleep 0"]);
}

#[test]
fn a_cancelled_check_with_a_newer_run_of_its_workflow_waits_then_reads_its_green() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, CANCELLED).ok(LISTED, "[]");
    s.ok(
        NEWER_RUNS,
        r#"[{"status":"in_progress","workflowName":"Checks"}]"#,
    );
    s.ok(HEAD_RUNS, "[]");
    green_after_one_wait(&s);
}

#[test]
fn a_cancelled_check_no_run_of_its_workflow_replaces_stops_at_checks_after_the_bounded_reads() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, CANCELLED).ok(ROLLUP, NO_ROLLUP);
    // an open run of another workflow is not the cancelled check's replacement
    s.ok(
        NEWER_RUNS,
        r#"[{"status":"queued","workflowName":"Deploy"}]"#,
    );
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 2);
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with(
            "cancelled: Checks, and no run of its workflow is left on the head to replace it"
        ),
        "{why}"
    );
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_cancelled_check_whose_replacement_registers_during_the_bounded_reads_reads_its_green() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, CANCELLED).ok(LISTED, "[]");
    s.ok(NEWER_RUNS, "[]")
        .ok(ROLLUP, NO_ROLLUP)
        .ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 3);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.sleeps(), ["sleep 0"]);
}

#[test]
fn a_green_watch_beside_a_rerun_with_no_check_yet_waits_for_it_ar_6084() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, RERUN_GAP);
    s.ok(
        HEAD_RUNS,
        r#"[{"status":"queued","workflowName":"shell tests","attempt":2}]"#,
    );
    s.ok(HEAD_RUNS, "[]");
    green_after_one_wait(&s);
}

#[test]
fn a_green_watch_beside_a_pending_run_of_a_workflow_no_check_lists_waits_for_it_ar_6084() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, GATE_GUARD_ONLY);
    s.ok(
        HEAD_RUNS,
        r#"[{"status":"pending","workflowName":"shell tests","attempt":1},{"status":"completed","conclusion":"success","workflowName":"gate guard","attempt":1}]"#,
    );
    s.ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_green_watch_beside_its_own_first_attempt_or_a_run_waiting_on_approval_is_green_at_once() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, RERUN_GAP);
    // a push run of its own held by concurrency, another workflow's run waiting on an environment, its own completed re-run
    s.ok(
        HEAD_RUNS,
        r#"[{"status":"pending","workflowName":"shell tests","attempt":1},{"status":"waiting","workflowName":"Deploy","attempt":1},{"status":"completed","conclusion":"success","workflowName":"shell tests","attempt":2}]"#,
    );
    let mut l = scripted(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert!(s.sleeps().is_empty());
}

#[test]
fn a_failed_read_of_the_runs_behind_a_green_watch_is_never_green() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, RERUN_GAP);
    s.on(HEAD_RUNS, 1, "", "gh: API rate limit exceeded (HTTP 403)\n");
    let mut l = scripted(&s, "");
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "reading the runs on the head: gh: API rate limit exceeded (HTTP 403)"
    );
}

#[test]
fn a_green_watch_that_lists_no_check_the_base_requires_waits_for_it_to_register_ar_6328() {
    let s = Script::new();
    s.ok(WATCH, "");
    s.ok(LISTED, GATE_GUARD_ONLY)
        .ok(LISTED, GATE_GUARD_ONLY)
        .ok(LISTED, GATE_LISTED);
    s.ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, REQUIRES_GATE);
    l.k.first_run_tries = 5;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 3);
    assert_eq!(s.sleeps(), ["sleep 60", "sleep 60"]);
}

#[test]
fn a_required_check_the_head_never_registers_stops_at_checks_naming_it_ar_6328() {
    let s = Script::new();
    s.ok(WATCH, "")
        .ok(LISTED, GATE_GUARD_ONLY)
        .ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, REQUIRES_GATE);
    l.k.first_run_tries = 2;
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with("required check gate never registered on the head"),
        "{why}"
    );
    assert_eq!(s.count(WATCH), 3);
}

#[test]
fn a_required_check_unlisted_beside_an_open_run_waits_on_the_run_without_spending_its_tries_ar_6328(
) {
    let s = Script::new();
    s.ok(WATCH, "");
    s.ok(LISTED, GATE_GUARD_ONLY)
        .ok(LISTED, GATE_GUARD_ONLY)
        .ok(LISTED, GATE_LISTED);
    s.ok(
        HEAD_RUNS,
        r#"[{"status":"queued","workflowName":"shell tests","attempt":1}]"#,
    );
    s.ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, REQUIRES_GATE);
    l.k.first_run_tries = 1;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 3);
}

#[test]
fn a_green_watch_that_lists_every_required_check_is_green_with_no_wait_ar_6328() {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, GATE_LISTED).ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, REQUIRES_GATE);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 1);
    assert!(s.sleeps().is_empty());
}

#[test]
fn a_check_that_registers_pending_after_a_green_watch_is_watched_again() {
    let s = Script::new();
    s.ok(WATCH, "");
    s.ok(
        LISTED,
        r#"[{"name":"gate guard","bucket":"pass","workflow":"gate guard"},{"name":"gate","bucket":"pending","workflow":"shell tests"}]"#,
    );
    s.ok(LISTED, "[]").ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn a_cancelled_check_of_an_older_run_of_its_workflow_is_no_verdict_ar_3095() {
    let s = Script::new();
    s.ok(WATCH, "")
        .ok(LISTED, TWIN_CANCELLED)
        .ok(NEWER_RUNS, "[]");
    s.ok(
        ROLLUP,
        &rollup(&[template(), old_gate(), new_gate(), new_fast()]),
    );
    s.ok(HEAD_RUNS, "[]");
    let mut l = scripted(&s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 1);
    assert!(s.sleeps().is_empty());
}

/// A cancelled matrix template whose rollup does not pass for it stays the verdict once the reads are spent.
fn cancelled_stays(listed: &str, entries: &[String], named: &str) {
    let s = Script::new();
    s.ok(WATCH, "").ok(LISTED, listed).ok(NEWER_RUNS, "[]");
    s.ok(ROLLUP, &rollup(entries));
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 1);
    let why = checks_failed(l.wait_checks());
    let want = format!("cancelled: {named}, and no run of its workflow is left on the head");
    assert!(why.starts_with(&want), "{why}");
}

#[test]
fn a_cancelled_check_of_its_workflows_newest_run_stays_the_verdict_ar_3095() {
    let other = [
        template(),
        twin("fast tier (unit 1)", "shell tests", "SUCCESS", 100, 11),
        twin("deploy", "Deploy", "SUCCESS", 101, 12),
    ];
    cancelled_stays(
        TWIN_CANCELLED,
        &other,
        "fast tier (${{ matrix.tier }} ${{ matrix.shard }})",
    );
}

#[test]
fn a_cancelled_matrix_job_whose_newer_run_has_no_job_matching_its_template_stays_the_verdict_ar_3095(
) {
    // the newer run is another event's, with only its gate: nothing in it replaced the matrix job
    let other = [
        template(),
        new_gate(),
        twin("fast tierX", "shell tests", "SUCCESS", 101, 13),
    ];
    cancelled_stays(
        TWIN_CANCELLED,
        &other,
        "fast tier (${{ matrix.tier }} ${{ matrix.shard }})",
    );
}

#[test]
fn a_cancelled_check_the_rollup_does_not_list_is_never_green_on_it_ar_3095() {
    let lint = r#"[{"name":"lint","bucket":"cancel","workflow":"shell tests"}]"#;
    cancelled_stays(lint, &[new_gate(), new_fast()], "lint");
}

/// The end of a watch that timed out over ROLLUP, with no open run on the head.
fn after_timeout(rollup: &str) -> Result<(), Stop> {
    let s = Script::new();
    s.on(WATCH, TIMED_OUT, "", "").ok(ROLLUP, rollup);
    s.ok(HEAD_RUNS, "[]")
        .ok(NEWER_RUNS, "[]")
        .ok(LOST_RUNNER, "");
    scripted(&s, "").wait_checks()
}

#[test]
fn after_a_watch_timeout_the_older_twin_runs_cancelled_jobs_and_failed_gate_are_no_verdict_ar_3095()
{
    let entries = [template(), old_gate(), new_gate(), new_fast()];
    assert_eq!(after_timeout(&rollup(&entries)), Ok(()));
}

#[test]
fn after_a_watch_timeout_a_cancelled_twin_with_the_higher_run_id_beside_its_passed_one_is_green_ar_11108(
) {
    // #6713: the cancelled gate guard's run id is the higher one, its passed twin ran later
    let entries = [
        r#"{"name":"gate guard","workflowName":"gate guard","status":"COMPLETED","conclusion":"CANCELLED","startedAt":"2026-12-21T22:38:49Z","completedAt":"2026-12-21T22:38:50Z","detailsUrl":"https://github.com/o/r/actions/runs/50916521236/job/157174239551"}"#.to_string(),
        r#"{"name":"gate guard","workflowName":"gate guard","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2026-12-21T22:40:00Z","completedAt":"2026-12-21T22:40:10Z","detailsUrl":"https://github.com/o/r/actions/runs/50916519708/job/157174242291"}"#.to_string(),
    ];
    assert_eq!(after_timeout(&rollup(&entries)), Ok(()));
}

#[test]
fn after_a_watch_timeout_a_failed_check_of_an_older_run_no_newer_entry_shares_a_name_with_stays_red_ar_3095(
) {
    let entries = [
        twin("only in the old run", "shell tests", "FAILURE", 100, 7),
        new_gate(),
        new_fast(),
    ];
    let why = checks_failed(after_timeout(&rollup(&entries)));
    assert!(why.starts_with("only in the old run"), "{why}");
}

/// The wait is green after one more watch, a minute after the first.
fn green_after_one_wait(s: &Script) {
    let mut l = scripted(s, "");
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 2);
    assert_eq!(s.sleeps(), ["sleep 60"]);
}
