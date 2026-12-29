//! `--outage` on a landing over scripted calls (`test_util::calls`): its gate, the run in place of the checks, the
//! note and the record step. The outage ops' own reads are `land::outage`'s tests. These were
//! agent_land_outage_land.bats cases.

use super::super::tests::{scripted, HEAD};
use super::super::Land;
use crate::land::gate::fail;
use crate::test_util::calls::Script;

const TREE: &str = "git ls-tree -d --name-only HEAD";
const FETCH: &str = "forge-pr fetch . 0 origin";
const OPEN_COUNT: &str = "--json status,conclusion -q";
const TIP: &str = "git rev-parse origin/main";
const BASE: &str = "fedcba9876543210";

/// An `--outage` landing of PR 42 from head ref x on a head with workflows.
fn outage_land(s: &Script) -> Land {
    s.ok(TREE, ".github/workflows")
        .ok(FETCH, "")
        .ok(OPEN_COUNT, "0");
    let mut l = scripted(s, "");
    l.c.head_ref = "x".into();
    l.c.outage = true;
    l
}

#[test]
fn the_gate_hands_the_store_its_reads_and_keeps_the_files_and_incident() {
    let s = Script::new();
    s.ok("outage-gate", "tests/unit/a.bats\nActions delayed (major)");
    let mut l = outage_land(&s);
    assert_eq!(l.outage_gate(), Ok(()));
    assert_eq!(
        s.count("outage-gate --pr 42 --repo  --fj  --pr-ref  --base main --remote origin --head-ref x --open-runs 0"),
        1,
        "{:?}",
        s.log()
    );
    assert!(
        s.log().iter().position(|c| c.contains(FETCH))
            < s.log().iter().position(|c| c.contains("outage-gate"))
    );
    assert_eq!(
        (l.outage.files.as_str(), l.outage.inc.as_str()),
        ("tests/unit/a.bats", "Actions delayed (major)")
    );
}

#[test]
fn a_head_with_no_workflow_or_a_forgejo_pr_or_a_refused_gate_stops_before_any_worker() {
    let s = Script::new();
    s.ok(TREE, "");
    let mut l = scripted(&s, "");
    assert_eq!(
        l.outage_gate(),
        fail("outage", "the head has no workflow, so no GitHub check gates it and an outage holds nothing up: agent-land 42 without --outage")
    );
    assert_eq!(s.count("outage-gate") + s.count(FETCH), 0);
    let mut l = scripted(&s, "");
    l.c.fj = "forge".into();
    assert_eq!(
        l.outage_gate(),
        fail(
            "outage",
            "#42 is on Forgejo; --outage stands in for GitHub Actions only"
        )
    );
    let s = Script::new();
    let why = "provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land 42 waits for the checks";
    s.on("outage-gate", 1, why, "");
    let mut l = outage_land(&s);
    assert_eq!(l.outage_gate(), fail("outage", why));
    assert_eq!(s.count("outage-run"), 0);
}

/// A landing past its gate, whose base reads TIPS in turn.
fn run_land(s: &Script, tips: &[&str]) -> Land {
    for t in tips {
        s.on(TIP, 0, t, "");
    }
    let mut l = outage_land(s);
    (l.outage.files, l.outage.inc) = ("tests/unit/a.bats".into(), "Actions delayed (major)".into());
    l
}

#[test]
fn the_run_tests_the_head_on_the_base_it_fetched_then_the_note_and_record_follow() {
    let s = Script::new();
    s.ok("outage-run", "12\nw1");
    s.ok(
        "outage-note",
        "Outage-land: GitHub: Actions delayed (major), w1, 12 tests",
    );
    s.ok(
        "outage-record",
        "outage-ci-42-r\nat:x\nlabel\ntitle\ndetail",
    );
    let mut l = run_land(&s, &[BASE]);
    assert_eq!(l.outage_run(), Ok(()));
    let run = format!("outage-run --pr 42 --repo  --fj  --pr-ref  --base main --head {HEAD} --base-sha {BASE} --files tests/unit/a.bats");
    assert_eq!(s.count(&run), 1);
    assert_eq!(
        s.count(TIP),
        2,
        "the base is read before the run and after its fetch"
    );
    assert_eq!(s.count(FETCH), 1);
    assert_eq!(
        (l.outage.tests.as_str(), l.outage.worker.as_str()),
        ("12", "w1")
    );
    assert_eq!(l.outage_note(), Ok(()));
    assert_eq!(
        s.count("outage-note --pr 42 --repo  --fj  --pr-ref  --base main --incident Actions delayed (major) --worker w1 --tests 12"),
        1
    );
    assert_eq!(
        l.outage.line,
        "Outage-land: GitHub: Actions delayed (major), w1, 12 tests"
    );
    assert_eq!(
        l.outage_steps(BASE),
        ["outage-ci-42-r", "at:x", "label", "title", "detail"]
    );
    assert_eq!(
        s.count(&format!("outage-record --pr 42 --repo  --fj  --pr-ref  --base main --merged {BASE} --line Outage-land: GitHub")),
        1
    );
}

#[test]
fn a_red_run_or_a_base_that_moved_during_it_merges_nothing() {
    let s = Script::new();
    let red = "the run on w1 exited 1, so nothing merged: fix the red, or agent-land 42 waits for Actions";
    s.on("outage-run", 1, red, "");
    let mut l = run_land(&s, &[BASE]);
    assert_eq!(l.outage_run(), fail("outage-run", red));
    assert_eq!(s.count(FETCH), 0);
    let s = Script::new();
    s.ok("outage-run", "12\nw1");
    let mut l = run_land(&s, &[BASE, "0000000000000000"]);
    assert_eq!(
        l.outage_run(),
        fail("outage-run", "origin/main moved past fedcba987654 during the run, so the merge it tested is not the one GitHub would make: agent-land 42 --outage again")
    );
}
