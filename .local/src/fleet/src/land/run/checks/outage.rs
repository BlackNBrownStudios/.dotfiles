//! The checks wait in a GitHub outage (`outage_wait`, `outage_retrigger`): a head with no checks while the status page
//! names an incident on Actions or Webhooks waits it out, then re-triggers CI once it is over; with no incident it
//! gives up as before. These were agent_land_outage.bats cases. #4530 (2026-12-03): its pull_request events fell in an
//! Actions incident, no run ever came, and the land gave up after 20 minutes of reads; GitHub never replays a dropped
//! event.

use super::super::tests::{scripted, HEAD};
use super::super::Land;
use super::flow::{checks_failed, HEAD_RUNS, LISTED, OPEN_COUNT, WATCH};
use crate::test_util::calls::Script;

const NONE: &str = "no checks reported on the 'x' branch\n";
/// The status page read (`outage-incident`): the open incident on Actions or Webhooks, "" for none.
const OUTAGE: &str = "outage-incident";
const INCIDENT: &str = "Actions delayed (major)";
const TREE: &str = "git ls-tree";
const REOPEN: &str = "pr-reopen";
const FETCH: &str = "forge-pr fetch . 0 origin";
const BEHIND: &str = "git rev-list --count HEAD..origin/main";
const RAN_CHECKS_REFUSAL: &str =
    "none reported, and --ran-checks lands only on checks that ran green";

/// A tier-3 land (--ran-checks) on a head with workflows: TRIES 2 reads and no first-run wait, so the outage read
/// comes right after them; the queued cadence is 7s.
fn land_outage(s: &Script) -> Land {
    s.ok(OPEN_COUNT, "0").ok(TREE, ".github/workflows");
    let mut l = scripted(s, "");
    l.ran_checks = true;
    (l.k.poll, l.k.queued_poll, l.k.tries) = (0, 7, 2);
    l
}

/// N watches that report no check, then one that ends green on a head that lists none and has no open run.
fn none_then_green(s: &Script, n: usize) {
    for _ in 0..n {
        s.on(WATCH, 1, NONE, "");
    }
    s.ok(WATCH, "").ok(LISTED, "[]").ok(HEAD_RUNS, "[]");
}

/// The base has not moved, so the re-trigger is a close and reopen.
fn base_current(s: &Script) {
    s.ok(FETCH, "").ok(BEHIND, "0");
}

/// Where the first logged line holding NEEDLE is, and the last.
fn at(s: &Script, needle: &str) -> (usize, usize) {
    let log = s.log();
    let mut hits = log.iter().enumerate().filter(|(_, l)| l.contains(needle));
    let first = hits.next().map(|(i, _)| i).expect(needle);
    let last = hits.next_back().map_or(first, |(i, _)| i);
    (first, last)
}

#[test]
fn no_checks_while_github_has_an_actions_incident_waits_it_out_then_reopens_the_pr_and_lands_on_that_runs_green(
) {
    let s = Script::new();
    none_then_green(&s, 5);
    base_current(&s);
    s.ok(REOPEN, "");
    // a page that cannot be read mid-outage is no recovery: the wait goes on
    s.ok(OUTAGE, INCIDENT)
        .on(OUTAGE, 1, "", "provider-status: not json\n")
        .ok(OUTAGE, INCIDENT)
        .ok(OUTAGE, "");
    let mut l = land_outage(&s);
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(OUTAGE), 4);
    assert_eq!(s.count(WATCH), 6);
    assert!(l.outage.open.is_empty());
    // one read inside the tries at CHECKS_POLL, then each read during the incident at the queued cadence
    assert_eq!(s.sleeps(), ["sleep 0", "sleep 7", "sleep 7", "sleep 7"]);
    // the reopen comes after the last empty watch and before the watch that went green
    let (reopen, _) = at(&s, REOPEN);
    let (_, last_watch) = at(&s, WATCH);
    let (_, last_outage) = at(&s, OUTAGE);
    assert!(last_outage < reopen && reopen < last_watch, "{:?}", s.log());
    assert_eq!(s.count(REOPEN), 1);
}

#[test]
fn no_checks_and_no_open_incident_keeps_the_give_up_with_no_outage_wait() {
    // NEGATIVE CONTROL: no incident (an incident on another component reads as none: outage.rs
    // only_an_actions_or_webhooks_incident_is_an_outage), and a status page that cannot be read
    for page in [(0, ""), (1, "provider-status: not json\n")] {
        let s = Script::new();
        s.on(WATCH, 1, NONE, "").on(OUTAGE, page.0, "", page.1);
        let mut l = land_outage(&s);
        assert_eq!(checks_failed(l.wait_checks()), RAN_CHECKS_REFUSAL);
        assert_eq!(s.count(OUTAGE), 1);
        assert_eq!(s.count(REOPEN), 0);
        assert!(l.outage.open.is_empty());
    }
    // a land that would land on none (tier 1 or 2, no --ran-checks) lands at once, incident or not, and never reads it
    let s = Script::new();
    s.on(WATCH, 1, NONE, "").ok(OUTAGE, INCIDENT);
    let mut l = land_outage(&s);
    l.ran_checks = false;
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count(OUTAGE), 0);
}

#[test]
fn an_incident_still_open_at_outage_wait_stops_at_checks_naming_it_with_nothing_reopened() {
    let s = Script::new();
    s.on(WATCH, 1, NONE, "").ok(OUTAGE, INCIDENT);
    let mut l = land_outage(&s);
    l.k.outage_wait = 0;
    let why = checks_failed(l.wait_checks());
    let head = &HEAD[..8];
    assert!(
        why.starts_with(&format!(
            "outage: GitHub: {INCIDENT}, still open after 0s with no checks on the head {head}: "
        )),
        "{why}"
    );
    assert!(why.ends_with("runs agent-land 42 --outage, which tests the pick on a fleet worker and merges past the gate"), "{why}");
    assert_eq!(s.count(REOPEN), 0);
}

#[test]
fn a_reopen_that_fails_after_the_close_stops_at_checks_with_the_ops_why() {
    // the op's line names the command that reopens the PR (land/checks.rs
    // a_reopen_that_fails_after_the_close_names_the_command_that_reopens_the_pr)
    let line = "#42 is closed and its reopen failed (GraphQL: Could not open the pull request): gh pr reopen 42, then re-run";
    let s = Script::new();
    none_then_green(&s, 3);
    base_current(&s);
    s.on(REOPEN, 1, &format!("{line}\n"), "");
    s.ok(OUTAGE, INCIDENT).ok(OUTAGE, "");
    let mut l = land_outage(&s);
    assert_eq!(checks_failed(l.wait_checks()), line);
    assert_eq!(s.count(WATCH), 3);
}

#[test]
fn a_base_that_moved_on_during_the_outage_re_triggers_ci_by_the_merge_up_push_with_no_reopen() {
    let s = Script::new();
    none_then_green(&s, 3);
    s.ok(FETCH, "").ok(BEHIND, "1");
    s.ok("pr-open-pending", "");
    s.ok("git merge -q --no-edit origin/main", "");
    s.ok("git push -q origin HEAD:refs/heads/", "");
    // no submodules to follow, and the pushed head reads mergeable at once
    s.on("git rev-parse --show-toplevel", 1, "", "");
    s.ok("pr-view", &format!("{HEAD} MERGEABLE"));
    s.ok(OUTAGE, INCIDENT).ok(OUTAGE, "");
    let mut l = land_outage(&s);
    l.c.head_ref = "pr-42".into();
    assert_eq!(l.wait_checks(), Ok(()));
    assert_eq!(s.count("git push -q origin HEAD:refs/heads/pr-42"), 1);
    assert_eq!(s.count(REOPEN), 0);
    let (push, _) = at(&s, "git push");
    let (_, last_watch) = at(&s, WATCH);
    assert!(push < last_watch, "{:?}", s.log());
}

/// ar-6496: a dispatched session waiting past HANDOFF_AFTER hands its item off, but not while it waits out an outage
/// (`handoff_armed` is off while `outage.open` names an incident): only the re-triggered run is one a fresh session can
/// land, so the incident stays open on the landing until its end re-triggers CI.
#[test]
fn a_landing_waiting_out_an_outage_holds_the_incident_open_until_ci_is_re_triggered() {
    let s = Script::new();
    base_current(&s);
    s.ok(REOPEN, "")
        .ok(OUTAGE, INCIDENT)
        .ok(OUTAGE, INCIDENT)
        .ok(OUTAGE, "");
    let mut l = land_outage(&s);
    let mut w = super::Wait {
        tries: 3,
        deadline: 0,
    };
    for _ in 0..2 {
        assert_eq!(l.outage_wait(&mut w), Ok(true));
        assert_eq!(l.outage.open, INCIDENT);
        assert_eq!(s.count(REOPEN), 0);
    }
    assert_eq!(l.outage_wait(&mut w), Ok(true));
    assert!(l.outage.open.is_empty());
    assert_eq!((s.count(REOPEN), w.tries), (1, 0));
}
