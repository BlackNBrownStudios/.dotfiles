//! The checks wait on a head with no check reported: the bounded reads, the first-run wait of a land that would refuse
//! none, the refusals, and the open-runs count read meanwhile. These were agent_land_checks.bats cases.

use super::super::tests::scripted;
use super::super::Land;
use super::flow::{checks_failed, HEAD_RUNS, LISTED, OPEN_COUNT, WATCH};
use crate::test_util::calls::Script;

pub(super) const NONE: &str = "no checks reported on the 'x' branch\n";
/// The outage read a land that would refuse none asks before it refuses (outage_wait); "" is no incident.
pub(super) const OUTAGE: &str = "outage-incident";
/// The read of the head's workflow directories (has_workflows): only a head with one waits for a first run or an outage.
pub(super) const TREE: &str = "git ls-tree";
pub(super) const WORKFLOWS: &str = ".github/workflows";

/// A watch that reports no check N times, then ends green on a head that lists no check and has no open run.
fn none_then_green(s: &Script, n: usize) {
    for _ in 0..n {
        s.on(WATCH, 1, NONE, "");
    }
    s.ok(WATCH, "").ok(LISTED, "[]").ok(HEAD_RUNS, "[]");
    s.ok(OPEN_COUNT, "0").ok(TREE, WORKFLOWS);
}

/// A landing that reads no check every time on a head whose workflow directories read TREE, POLL 0 and TRIES reads
/// before it is spent.
fn never_reported(s: &Script, policy: &str, tries: u32, tree: &str) -> Land {
    s.on(WATCH, 1, NONE, "").ok(OPEN_COUNT, "0").ok(OUTAGE, "");
    s.ok(TREE, tree);
    let mut l = scripted(s, policy);
    (l.k.poll, l.k.tries) = (0, tries);
    l
}

#[test]
fn no_checks_reported_is_read_a_bounded_number_of_times_then_lands_on_the_local_gate() {
    let s = Script::new();
    let mut l = never_reported(&s, "", 3, WORKFLOWS);
    // a land that lands on the local gate takes no first-run wait
    l.k.first_run_tries = 5;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 3);
    assert_eq!(s.sleeps(), ["sleep 0", "sleep 0"]);
    assert_eq!(s.count(OUTAGE) + s.count(TREE), 0);
}

/// ar-1375: #1710's first run came 213s after gh pr create, past the CHECKS_TRIES reads, and a tier-3 land refused "none
/// reported" for a run that did not exist yet.
#[test]
fn no_checks_yet_on_a_land_that_would_refuse_waits_for_the_heads_first_run_then_reads_its_green() {
    let s = Script::new();
    none_then_green(&s, 4);
    let mut l = scripted(&s, "");
    l.ran_checks = true;
    (l.k.poll, l.k.queued_poll, l.k.tries, l.k.first_run_tries) = (0, 7, 2, 5);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 5);
    // one CHECKS_POLL sleep inside CHECKS_TRIES, then the queued cadence
    assert_eq!(s.sleeps(), ["sleep 0", "sleep 7", "sleep 7", "sleep 7"]);
}

#[test]
fn a_tier_3_land_whose_first_run_registers_late_waits_for_it_and_reads_its_green_1710() {
    let s = Script::new();
    none_then_green(&s, 3);
    let mut l = scripted(&s, "");
    l.c.tier = "3".into();
    (l.k.poll, l.k.queued_poll, l.k.tries, l.k.first_run_tries) = (0, 7, 2, 5);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(WATCH), 4);
}

#[test]
fn no_first_run_within_the_first_run_wait_stops_at_checks_after_tries_plus_that_many_reads() {
    let s = Script::new();
    let mut l = never_reported(&s, "", 2, WORKFLOWS);
    l.ran_checks = true;
    (l.k.queued_poll, l.k.first_run_tries) = (7, 3);
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "none reported, and --ran-checks lands only on checks that ran green"
    );
    assert_eq!(s.count(WATCH), 5);
    // the outage read is asked once the first-run wait is spent, and no incident is open
    assert_eq!(s.count(OUTAGE), 1);
}

#[test]
fn a_head_with_no_workflow_files_gets_no_first_run_wait_and_a_land_that_refuses_none_refuses_after_tries(
) {
    let s = Script::new();
    let mut l = never_reported(&s, "", 2, "");
    l.ran_checks = true;
    (l.k.queued_poll, l.k.first_run_tries) = (7, 5);
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "none reported, and --ran-checks lands only on checks that ran green"
    );
    assert_eq!(s.count(WATCH), 2);
    // no workflow, so no outage holds a check up either
    assert_eq!(s.count(OUTAGE), 0);
    assert_eq!(s.sleeps(), ["sleep 0"]);
}

#[test]
fn no_checks_with_ran_checks_a_direct_runs_landing_stops_at_checks_as_tier_3_does() {
    let s = Script::new();
    let mut l = never_reported(&s, "", 2, WORKFLOWS);
    l.ran_checks = true;
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "none reported, and --ran-checks lands only on checks that ran green"
    );
    assert_eq!(s.count(WATCH), 2);
}

#[test]
fn no_checks_on_a_base_that_requires_checks_stops_at_checks_naming_the_base() {
    // classic protection and a ruleset read to the same policy lines (pr.rs github_policy_reads_rules_then_the_classic_protection)
    let s = Script::new();
    let mut l = never_reported(
        &s,
        "required yes\nrequired_names [\"Checks\"]",
        1,
        WORKFLOWS,
    );
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with(
            "none reported on the head, and origin/main requires checks, so GitHub would refuse the merge"
        ),
        "{why}"
    );
}

#[test]
fn no_checks_on_a_base_that_requires_up_to_date_branches_but_names_no_check_lands() {
    let s = Script::new();
    let mut l = never_reported(&s, "strict yes", 1, WORKFLOWS);
    assert_eq!(l.wait_checks(), Ok(()));
}

#[test]
fn a_failed_read_of_the_heads_open_runs_is_never_0_open_a_lost_connection_reads_again_ar_2235() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "");
    s.on(OPEN_COUNT, 1, "", "gh: Server Error (HTTP 502)\n");
    let mut l = scripted(&s, "");
    l.ran_checks = true;
    (l.k.poll, l.k.tries) = (0, 1);
    // each lost read is retried until the retries are spent, and none is read as no run
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "lost the connection to the API 6 times: gh: Server Error (HTTP 502)"
    );
    assert_eq!(s.count(OPEN_COUNT), 6);
}

#[test]
fn a_failed_read_of_the_heads_open_runs_that_is_no_lost_connection_stops_at_checks_ar_2235() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "");
    s.on(
        OPEN_COUNT,
        1,
        "",
        "gh: API rate limit exceeded (HTTP 403)\n",
    );
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 1);
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "reading the runs on the head: gh: API rate limit exceeded (HTTP 403)"
    );
}

#[test]
fn an_open_runs_answer_that_is_not_a_count_is_a_failed_read_never_0_open_ar_2235() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "");
    s.ok(OPEN_COUNT, "A new release of gh is available");
    let mut l = scripted(&s, "");
    (l.k.poll, l.k.tries) = (0, 1);
    let why = checks_failed(l.wait_checks());
    assert_eq!(
        why,
        "reading the runs on the head: not a count: A new release of gh is available"
    );
}
