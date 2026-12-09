//! The rail head by work held (`work_rank`): the in-flight step whose items sat the most minutes.

use super::tests::{build, pipe, queue, stages};
use super::*;
use crate::pipeline::Reason;

#[test]
fn the_step_that_held_the_most_work_heads_the_rail_over_an_older_item() {
    // One item in running for the whole 24h, sixty on a PR for ten hours each: the pile wins.
    let mut p = pipe(0.5);
    p.steps.push(Step {
        step: "running".into(),
        wip: Some(1),
        work_min_24h: Some(1440.0),
        ..Step::default()
    });
    p.steps.push(Step {
        step: "review".into(),
        wip: Some(60),
        work_min_24h: Some(36000.0),
        why: vec![Reason {
            reason: "land failed, checks: gate".into(),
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
        (h.text.as_str(), h.key.as_str()),
        (
            "Bottleneck: on a PR, 60 items, 600h of work in 24h (96%): land failed, checks: gate (31).",
            "review"
        )
    );
    // Waiting's work opens running, the state it is a part of. Under an hour reads in minutes, and
    // with steps unreported there is no share to give.
    let mut p = pipe(0.5);
    let w = p.steps.iter_mut().find(|s| s.step == "waiting").unwrap();
    w.work_min_24h = Some(20.0);
    let r = build(Some(&queue()), Some(p), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(h.key, "running");
    assert!(h.text.ends_with(", 20m of work in 24h."), "{}", h.text);
    // NEGATIVE CONTROL: a snapshot with no work minutes names no step by work.
    let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert!(r.head.as_ref().is_none_or(|h| !h.text.contains("of work")));
}
