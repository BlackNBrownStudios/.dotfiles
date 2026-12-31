//! `--outage` through the landing's own wiring (the factory definition's gates in order, then the merge): the outage
//! gate stands in for the catch-up, the worker's run for the checks wait, and the Outage-land line is written before
//! the merge. Each op's own cases are `land::outage::tests` and `land::run::outage::tests`.

use super::super::tests::{scripted, HEAD};
use crate::land::gate::Stop;
use crate::land::run::Land;
use fleet_base::test_util::calls::Script;

const BASE: &str = "5eedbase5eedbase";
const LINE: &str = "Outage-land: GitHub: Actions delayed (major), w1, 3 tests";

/// An `--outage` landing of o/r#42, on the fixture factory definition's gates, whose every call answers as on an Actions incident with a quiet head: the gate picks
/// one file, w1 runs 3 tests green, the base stays at BASE and the merge reads MERGED. A test adds its own answer for
/// a needle first, since the first rule added answers.
fn outage(s: &Script) -> Land {
    s.ok("git ls-tree -d", ".github/workflows");
    s.ok("gh run list --commit", "0");
    s.ok("outage-gate", "unit/a.bats\nActions delayed (major)");
    s.ok("git rev-parse origin/main", BASE);
    s.ok("outage-run", "3\nw1");
    s.ok("outage-note", LINE);
    s.ok("-- labels", "");
    s.ok("-- state .state", "MERGED");
    // The item's draw the land rules' tier-3 `sample` reads.
    s.ok("cksum", "1 9");
    for quiet in [
        "agent-queue ",
        "fleet-dispatch item-tier",
        " check land",
        " scopes",
        "agent-core forge ",
        "git merge-base",
        "git diff ",
        "git ls-tree --full-tree",
        "shape-grow",
        "protected-gate",
        "pr-merge",
    ] {
        s.ok(quiet, "");
    }
    s.env(
        "AGENT_FACTORY_DIR",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        ),
    );
    // The repo's own ask policy, which the validate gate reads to tell a critical change.
    s.env(
        "AGENT_ASK_PROMPT",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/agent-ask/policy.md"
        ),
    );
    let mut l = scripted(s, "");
    l.read_definition().unwrap();
    (l.c.item, l.c.pr_ref) = ("ship".into(), "o/r#42".into());
    (l.c.outage, l.admin) = (true, true);
    l.c.body = "The change.\n\nRemoved: none, a test body".into();
    l
}

fn at(log: &[String], needle: &str) -> usize {
    log.iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no {needle}: {log:?}"))
}

#[test]
fn an_outage_landing_waits_on_no_check_runs_the_pick_on_a_worker_and_notes_the_body_before_an_admin_merge(
) {
    let s = Script::new();
    let mut l = outage(&s);
    assert_eq!(l.merge_or_record(), Ok(()));
    let log = s.log();
    assert_eq!(s.count("pr checks") + s.count("git push"), 0, "{log:?}");
    assert_eq!(
        s.count("agent-core forge fetch"),
        2,
        "before the gate and after the run: {log:?}"
    );
    assert!(
        log[at(&log, "outage-gate")].contains("--open-runs 0 --"),
        "{log:?}"
    );
    let run = &log[at(&log, "outage-run")];
    assert!(
        run.contains(&format!(
            "--head {HEAD} --base-sha {BASE} --files unit/a.bats --"
        )),
        "{run}"
    );
    assert!(at(&log, "outage-gate") < at(&log, "shape-grow"), "{log:?}");
    assert!(
        at(&log, "protected-gate") < at(&log, "outage-note"),
        "{log:?}"
    );
    assert!(at(&log, "outage-note") < at(&log, "pr-merge"), "{log:?}");
    assert!(log[at(&log, "outage-note")]
        .contains("--incident Actions delayed (major) --worker w1 --tests 3 --"));
    assert!(
        log[at(&log, "pr-merge")].contains(" --admin -- "),
        "{log:?}"
    );
    assert_eq!(l.outage.line, LINE);
}

#[test]
fn a_refused_outage_gate_stops_at_outage_before_any_run_or_merge() {
    let s = Script::new();
    s.on(
        "outage-gate",
        1,
        "no open GitHub incident on Actions or Webhooks: land it the normal way\n",
        "",
    );
    let mut l = outage(&s);
    let Err(Stop::Fail(step, why)) = l.merge_or_record() else {
        panic!("{:?}", s.log())
    };
    assert_eq!(
        (step, why.contains("no open GitHub incident")),
        ("outage", true),
        "{why}"
    );
    assert_eq!(
        s.count("outage-run") + s.count("pr-merge") + s.count("outage-note"),
        0
    );
}

#[test]
fn a_head_with_no_workflow_is_refused_before_the_gate_op() {
    let s = Script::new();
    s.ok("git ls-tree -d", "");
    let mut l = outage(&s);
    let Err(Stop::Fail(step, why)) = l.merge_or_record() else {
        panic!("{:?}", s.log())
    };
    assert_eq!(step, "outage");
    assert!(
        why.starts_with("the head has no workflow, so no GitHub check gates it"),
        "{why}"
    );
    assert_eq!(s.count("outage-gate") + s.count("pr-merge"), 0);
}

#[test]
fn a_base_that_moved_during_the_run_merges_nothing() {
    let s = Script::new();
    s.ok("git rev-parse origin/main", BASE)
        .ok("git rev-parse origin/main", "feedfacefeedface");
    let mut l = outage(&s);
    let Err(Stop::Fail(step, why)) = l.merge_or_record() else {
        panic!("{:?}", s.log())
    };
    assert_eq!(step, "outage-run");
    assert!(
        why.starts_with("origin/main moved past 5eedbase5eed during the run"),
        "{why}"
    );
    assert_eq!(s.count("outage-note") + s.count("pr-merge"), 0);
}

#[test]
fn a_rerun_on_a_merged_pr_recalls_the_line_and_files_the_tests_run_from_it() {
    let s = Script::new();
    s.ok("outage-recall", &format!("{LINE}\n"));
    s.ok(
        "outage-record",
        "outage-ci-42-r\nat:2026-12-29T10:00\ntests.yml on main\ncheck(ci): run tests.yml on main for o/r#42\no/r#42 merged.",
    );
    s.ok("agent-queue add", "outage-ci-42-r");
    let mut l = outage(&s);
    l.state = "MERGED".into();
    l.oid = "fedcba9876543210".into();
    assert_eq!(l.merge_or_record(), Ok(()));
    assert_eq!(l.outage.line, LINE);
    l.outage_record();
    let log = s.log();
    assert!(
        log[at(&log, "outage-record")]
            .contains(&format!("--merged fedcba9876543210 --line {LINE} --")),
        "{log:?}"
    );
    let add = &log[at(&log, "agent-queue add")];
    assert!(
        add.contains("--slug outage-ci-42-r --tags at:2026-12-29T10:00"),
        "{add}"
    );
    assert!(
        add.ends_with("check(ci): run tests.yml on main for o/r#42\n\no/r#42 merged."),
        "{add}"
    );
    assert_eq!(s.count("pr-merge") + s.count("outage-gate"), 0, "{log:?}");
}
