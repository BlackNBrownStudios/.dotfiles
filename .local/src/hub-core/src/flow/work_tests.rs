//! Flow's Stats table: a typed row per main state, its 24h flow, wait, the work it held and its
//! top reason, every number the snapshot's step.

use super::tests::{pipe, stages};
use super::*;
use crate::pipeline::Reason;
use crate::table::{Row, Val};

#[test]
fn a_stage_row_reads_its_flow_wait_work_and_top_reason() {
    let mut p = pipe(0.5);
    p.steps.retain(|s| s.stage != "running");
    for s in p.steps.iter_mut() {
        s.work_min_24h.get_or_insert(0.0);
    }
    p.steps.push(Step {
        stage: "review".into(),
        work_min_24h: Some(0.0),
        ..Step::default()
    });
    let why = |r: &str, n| Reason {
        reason: Shown::note(r),
        n,
    };
    p.steps.push(Step {
        stage: "running".into(),
        in_24h: Some(40),
        out_24h: Some(31),
        age_p50_min: Some(360.0),
        age_p90_min: Some(1140.0),
        work_min_24h: Some(36000.0),
        why: vec![
            why("runnable", 9),
            why("land failed, checks: gate", 60),
            why("stalled, no output from the session for an hour", 48),
            why("no session", 31),
        ],
        ..Step::default()
    });
    let rows = stats(Some(&p), &stages()).unwrap();
    // One row per main state, in the rail's order.
    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    let rail = super::tests::build(None, Some(p.clone()), &stages());
    let nodes: Vec<&str> = rail.nodes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys, nodes);
    let running = rows.iter().find(|r| r.key == "running").unwrap();
    assert_eq!(
        running,
        &StageRow {
            key: "running".into(),
            label: running.label.clone(),
            in_24h: Some(40),
            out_24h: Some(31),
            wait_p50_min: Some(360.0),
            wait_p90_min: Some(1140.0),
            work_min: Some(36000.0),
            work_pct: Some(100.0),
            // Whole, never cut; `runnable` and a land failure are not why work stops here.
            reason: Some(Shown::note(
                "stalled, no output from the session for an hour"
            )),
            reason_n: Some(48),
        }
    );
    // The table sorts on the numbers, not on their words.
    assert_eq!(running.val("p90"), Val::Num(1140.0));
    // NEGATIVE CONTROL: no snapshot, no table, never a row of blanks that reads as quiet.
    assert_eq!(stats(None, &stages()), None);
}

#[test]
fn running_carries_its_share_of_the_work_and_a_store_has_none() {
    let mut p = pipe(0.5);
    for (k, m) in [("queued", 0.0), ("running", 180.0), ("backlog", 9000.0)] {
        p.steps
            .iter_mut()
            .find(|s| s.stage == k)
            .unwrap()
            .work_min_24h = Some(m);
    }
    p.steps.push(Step {
        stage: "review".into(),
        work_min_24h: Some(180.0),
        ..Step::default()
    });
    let rows = stats(Some(&p), &stages()).unwrap();
    let at = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
    assert_eq!(
        (at("running").work_min, at("running").work_pct),
        (Some(180.0), Some(50.0))
    );
    // NEGATIVE CONTROL: the backlog is a store, so its minutes are no work held.
    assert_eq!(at("backlog").work_min, None);
    // A step that reported no work leaves the share out rather than inflate it.
    p.steps.retain(|s| s.stage != "review");
    let rows = stats(Some(&p), &stages()).unwrap();
    let running = rows.iter().find(|r| r.key == "running").unwrap();
    assert_eq!((running.work_min, running.work_pct), (Some(180.0), None));
}
