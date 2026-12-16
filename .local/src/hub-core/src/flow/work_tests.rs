//! The rail head by work held (`work_rank`): the in-flight step whose items sat the most minutes.

use super::tests::{build, pipe, queue, stages};
use super::*;
use crate::pipeline::Reason;

#[test]
fn the_step_that_held_the_most_work_heads_the_rail_over_an_older_item() {
    // One item in running for the whole 24h, sixty on a PR for ten hours each: the pile wins.
    let mut p = pipe(0.5);
    p.steps.push(Step {
        chain_step: "running".into(),
        wip: Some(1),
        work_min_24h: Some(1440.0),
        ..Step::default()
    });
    p.steps.push(Step {
        chain_step: "review".into(),
        wip: Some(60),
        work_min_24h: Some(36000.0),
        why: vec![Reason {
            reason: Shown::note("land failed, checks: gate"),
            n: 31,
        }],
        ..Step::default()
    });
    for s in p.steps.iter_mut() {
        s.work_min_24h.get_or_insert(0.0);
    }
    let r = build(Some(&queue()), Some(p), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.key.as_str()),
        (
            "Bottleneck: on a PR, 60 items, 600h of work in 24h (96%): land failed, checks: gate (31).",
            "review"
        )
    );
    // Waiting's work opens running, the state it is a part of. Under an hour reads in minutes, and
    // with steps unreported there is no share to give.
    let mut p = pipe(0.5);
    let w = p
        .steps
        .iter_mut()
        .find(|s| s.chain_step == "waiting")
        .unwrap();
    w.work_min_24h = Some(20.0);
    let r = build(Some(&queue()), Some(p), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(h.key, "running");
    assert!(
        h.text.full().ends_with(", 20m of work in 24h."),
        "{}",
        h.text
    );
    // NEGATIVE CONTROL: a snapshot with no work minutes names no step by work.
    let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert!(r
        .head
        .as_ref()
        .is_none_or(|h| !h.text.full().contains("of work")));
}

#[test]
fn a_state_strip_reads_its_flow_wait_work_and_top_reasons() {
    let mut p = pipe(0.5);
    for s in p.steps.iter_mut() {
        s.work_min_24h.get_or_insert(0.0);
    }
    p.steps.push(Step {
        chain_step: "running".into(),
        work_min_24h: Some(0.0),
        ..Step::default()
    });
    p.steps.push(Step {
        chain_step: "review".into(),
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
                reason: Shown::note("land failed, conflict with origin/main after the rebase"),
                n: 48,
            },
            Reason {
                reason: Shown::note("land failed, checks: gate"),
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
    let n = r.nodes.iter().find(|n| n.key == "review").unwrap();
    assert_eq!(
        n.strip,
        [
            "24h in 40, out 31",
            "wait p50 6h00m, p90 19h00m",
            "600h of work, 100%",
            "land failed, conflict with origin/main after... 48",
            "land failed, checks: gate 31",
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
            .find(|s| s.chain_step == k)
            .unwrap()
            .work_min_24h = Some(m);
    }
    p.steps.push(Step {
        chain_step: "running".into(),
        work_min_24h: Some(120.0),
        ..Step::default()
    });
    p.steps.push(Step {
        chain_step: "review".into(),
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
