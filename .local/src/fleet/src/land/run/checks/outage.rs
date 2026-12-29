//! The checks wait on a head with no checks while GitHub has an incident (outage_wait, outage_retrigger): the wait,
//! its re-trigger once the incident clears, and its bound. These were agent_land_outage.bats cases; the incident read
//! itself (components, an unreadable page) is `land::outage`'s, tested in `land/outage/tests.rs`.

use super::super::tests::scripted;
use super::super::Land;
use super::flow::{checks_failed, HEAD_RUNS, LISTED, OPEN_COUNT, WATCH};
use super::none::{NONE, OUTAGE, TREE, WORKFLOWS};
use crate::test_util::calls::Script;

const INCIDENT: &str = "Actions delayed (major)\n";
const REOPEN: &str = "pr-reopen";
/// The fetch and the count of the base's commits the head lacks, which the re-trigger reads before it reopens.
const FETCH: &str = "forge-pr fetch . 0 origin";
const BEHIND: &str = "git rev-list --count HEAD..origin/main";
const HEAD: &str = "git rev-parse HEAD";

/// A land on a tier-3 head (--ran-checks) whose workflow directories read TREE: CHECKS_TRIES 2 reads, no first-run
/// wait, so the outage read comes right after them, and the queued cadence is 7s.
fn on_ran_checks(s: &Script, tree: &str) -> Land {
    s.ok(TREE, tree);
    let mut l = scripted("");
    l.ran_checks = true;
    (l.k.poll, l.k.queued_poll, l.k.tries) = (0, 7, 2);
    l
}

/// The index in the log of the first call that matches NEEDLE at or after FROM.
fn at(log: &[String], from: usize, needle: &str) -> usize {
    from + log[from..]
        .iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no {needle:?} after {from}: {log:#?}"))
}

/// #4530 (2026-12-03): its pull_request events fell in an Actions incident, no run ever came, and the land gave up
/// after 20 minutes of reads; GitHub never replays a dropped event.
#[test]
fn no_checks_while_github_has_an_actions_incident_waits_it_out_then_reopens_the_pr_and_reads_that_runs_green(
) {
    let s = Script::new();
    for _ in 0..5 {
        s.on(WATCH, 1, NONE, "");
    }
    s.ok(WATCH, "")
        .ok(LISTED, "[]")
        .ok(HEAD_RUNS, "[]")
        .ok(OPEN_COUNT, "0");
    // a page that cannot be read mid-outage is no recovery: the wait goes on
    s.ok(OUTAGE, INCIDENT)
        .on(OUTAGE, 1, "", "")
        .ok(OUTAGE, INCIDENT)
        .ok(OUTAGE, "");
    s.ok(FETCH, "").ok(BEHIND, "0\n").ok(REOPEN, "");
    let mut l = on_ran_checks(&s, WORKFLOWS);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(OUTAGE), 4);
    assert_eq!(s.count(WATCH), 6);
    // each read during the incident waits the queued cadence
    assert_eq!(s.sleeps(), ["sleep 0", "sleep 7", "sleep 7", "sleep 7"]);
    // the reopen comes after the clear read and the fifth empty watch, and before the watch that went green
    let log = s.log();
    let clear = (0..4).fold(0, |i, _| at(&log, i, OUTAGE) + 1);
    let reopen = at(&log, clear, REOPEN);
    assert_eq!(s.count(BEHIND), 1);
    assert!(at(&log, clear, BEHIND) < reopen);
    let watches: Vec<usize> = (0..log.len()).filter(|&i| log[i].contains(WATCH)).collect();
    assert!(watches[4] < reopen && reopen < watches[5], "{log:#?}");
}

#[test]
fn negative_control_no_incident_keeps_the_give_up_and_an_unread_page_with_none_open_is_no_outage() {
    for (rc, out) in [(0, ""), (1, "")] {
        let s = Script::new();
        s.on(WATCH, 1, NONE, "")
            .ok(OPEN_COUNT, "0")
            .on(OUTAGE, rc, out, "");
        let mut l = on_ran_checks(&s, WORKFLOWS);
        let why = checks_failed(l.wait_checks());
        assert_eq!(
            why,
            "none reported, and --ran-checks lands only on checks that ran green"
        );
        assert_eq!(s.count(OUTAGE), 1);
        assert_eq!(s.count(REOPEN), 0);
    }
}

#[test]
fn a_land_that_lands_on_none_lands_at_once_with_an_incident_open_and_never_reads_it() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "")
        .ok(OPEN_COUNT, "0")
        .ok(OUTAGE, INCIDENT);
    let mut l = on_ran_checks(&s, WORKFLOWS);
    l.ran_checks = false;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(OUTAGE) + s.count(TREE), 0);
}

#[test]
fn a_head_with_no_workflow_files_never_reads_the_status_page() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "")
        .ok(OPEN_COUNT, "0")
        .ok(OUTAGE, INCIDENT);
    let mut l = on_ran_checks(&s, "");
    let why = checks_failed(l.wait_checks());
    assert!(why.starts_with("none reported"), "{why}");
    assert_eq!(s.count(OUTAGE), 0);
}

#[test]
fn an_incident_still_open_at_outage_wait_stops_at_checks_naming_it_with_nothing_reopened() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "")
        .ok(OPEN_COUNT, "0")
        .ok(OUTAGE, INCIDENT);
    s.ok(HEAD, "0123456789abcdef\n");
    let mut l = on_ran_checks(&s, WORKFLOWS);
    l.k.outage_wait = 0;
    let why = checks_failed(l.wait_checks());
    assert!(
        why.starts_with("outage: GitHub: Actions delayed (major), still open after 0s with no checks on the head 0123456"),
        "{why}"
    );
    assert_eq!(s.count(REOPEN) + s.count(FETCH), 0);
}

#[test]
fn a_reopen_that_fails_stops_at_checks_with_its_line() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "").ok(OPEN_COUNT, "0");
    s.ok(OUTAGE, INCIDENT).ok(OUTAGE, "");
    s.ok(FETCH, "").ok(BEHIND, "0\n");
    let line = "#42 is closed and its reopen failed (GraphQL: Could not open the pull request): gh pr reopen 42, then re-run";
    s.on(REOPEN, 1, &format!("{line}\n"), "");
    let mut l = on_ran_checks(&s, WORKFLOWS);
    assert_eq!(checks_failed(l.wait_checks()), line);
    assert_eq!(s.count(REOPEN), 1);
}
