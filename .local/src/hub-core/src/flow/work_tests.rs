//! A state's strip: its 24h flow, wait, the work it held and its top reasons.

use super::tests::{build, pipe, queue, stages};
use super::*;
use crate::pipeline::Reason;

#[test]
fn a_state_strip_reads_its_flow_wait_work_and_top_reasons() {
    let mut p = pipe(0.5);
    for s in p.steps.iter_mut() {
        s.work_min_24h.get_or_insert(0.0);
    }
    p.steps.push(Step {
        stage: "review".into(),
        work_min_24h: Some(0.0),
        ..Step::default()
    });
    p.steps.push(Step {
        stage: "running".into(),
        in_24h: Some(40),
        out_24h: Some(31),
        age_p50_min: Some(360.0),
        age_p90_min: Some(1140.0),
        work_min_24h: Some(36000.0),
        why: vec![
            Reason {
                reason: Shown::note("runnable"),
                n: 9,
            },
            Reason {
                reason: Shown::note("stalled, no output from the session for an hour"),
                n: 48,
            },
            Reason {
                reason: Shown::note("no session"),
                n: 31,
            },
            Reason {
                reason: Shown::note("third"),
                n: 2,
            },
        ],
        ..Step::default()
    });
    let r = build(Some(&queue()), Some(p), &stages());
    let n = r.nodes.iter().find(|n| n.key == "running").unwrap();
    assert_eq!(
        n.strip,
        [
            "24h in 40, out 31",
            "wait p50 6h00m, p90 19h00m",
            "600h of work, 100%",
            "stalled, no output from the session for an h... 48",
            "no session 31",
        ]
    );
    // NEGATIVE CONTROL: no snapshot, no strip.
    let r = build(Some(&queue()), None, &stages());
    assert!(r.nodes.iter().all(|n| n.strip.is_empty()));
}

#[test]
fn running_strip_carries_waiting_work_and_a_store_strip_has_none() {
    let mut p = pipe(0.5);
    for (k, m) in [("queued", 0.0), ("waiting", 60.0), ("backlog", 9000.0)] {
        p.steps
            .iter_mut()
            .find(|s| s.stage == k)
            .unwrap()
            .work_min_24h = Some(m);
    }
    p.steps.push(Step {
        stage: "running".into(),
        work_min_24h: Some(120.0),
        ..Step::default()
    });
    p.steps.push(Step {
        stage: "review".into(),
        work_min_24h: Some(180.0),
        ..Step::default()
    });
    let r = build(Some(&queue()), Some(p), &stages());
    let strip = |k: &str| r.nodes.iter().find(|n| n.key == k).unwrap().strip.clone();
    assert!(
        strip("running")
            .iter()
            .any(|l| l.full() == "3h of work, 50%"),
        "{:?}",
        strip("running")
    );
    assert!(!strip("backlog")
        .iter()
        .any(|l| l.full().contains("of work")));
}
