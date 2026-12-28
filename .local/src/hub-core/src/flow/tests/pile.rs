//! The head names where work piles up, and on a PR says its land failures by cause (ar-10157).

use super::*;

/// 2026-12-17's queue: the pass held 9 items on hold and 3 on razer-laptop's memory.
fn queue_held_on_razer() -> Queue {
    let feed = [
        "summary_dispatch.passes_cut=4",
        "summary_dispatch.runnable=12",
    ];
    let p = crate::pass_health::last(&crate::pass_health::tests::held_on_razer()).unwrap();
    let now = p.epoch.unwrap() + 60;
    let mut q = queue();
    q.verdict = Some(crate::queue_verdict::tests::judge(&feed).with_pass(Ok(Some(p.at(now))), now));
    q
}

/// On a PR over 24h, past its bound: 20 in, 2 out, 19 land failures on the fast tier and 3 on a
/// conflict, and one reason that is no land failure.
fn prs_piled(mut p: Pipeline) -> Pipeline {
    let why = |r: &str, n| Reason {
        reason: Shown::note(r),
        n,
    };
    p.steps.push(Step {
        stage: "review".into(),
        in_24h: Some(20),
        out_24h: Some(2),
        score: Some(2.0),
        why: vec![
            why("land failed, checks: fast tier", 19),
            why("land failed, conflict with origin/main", 3),
            why("no PR found", 2),
        ],
        ..Step::default()
    });
    p
}

/// Two items on a PR, the older parked two days before the rail's clock (0).
fn with_prs(mut q: Queue) -> Queue {
    let on_pr = |slug: &str, pr: &str, at: &str| Item {
        slug: slug.into(),
        state: State::Review,
        pr: Some(pr.into()),
        review: Some(at.into()),
        ..Item::default()
    };
    q.items.extend([
        on_pr(
            "ar-1",
            "BlackNBrownStudios/.dotfiles#6012",
            "1969-12-30T00:00:00Z",
        ),
        on_pr(
            "ar-2",
            "BlackNBrownStudios/.dotfiles#6150",
            "1969-12-31T23:00:00Z",
        ),
    ]);
    q
}

#[test]
fn the_head_names_the_most_held_cause_with_its_owner() {
    let r = build(Some(&queue_held_on_razer()), Some(pipe(0.5)), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.tone, h.key.as_str()),
        (
            "Bottleneck: up next, 9 held: hold. Owner: fleet-dispatch run, kick, start.",
            Level::Warn,
            "queued"
        )
    );
    assert_eq!(r.open_key, "queued");
    // NEGATIVE CONTROL: no pass held anything and every step let out what came in: no head.
    let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert_eq!(r.head, None);
}

#[test]
fn the_head_names_on_a_pr_when_more_piled_there_and_it_lists_land_failures_by_cause() {
    let q = with_prs(queue_held_on_razer());
    let r = build(Some(&q), Some(prs_piled(pipe(0.5))), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.key.as_str()),
        (
            "Bottleneck: on a PR, 24h in 20, out 2: land failed, checks: fast tier (19). Owner: agent-land.",
            "review"
        )
    );
    let review = node_at(&r, "review");
    assert_eq!(
        subs(review),
        [
            "past bound, +18 in 24h",
            "failed checks: fast tier 19",
            "failed conflict with origin/main 3",
            "oldest .dotfiles#6012, 2.0d",
        ]
    );
    let oldest = review.subs.last().unwrap();
    assert_eq!(
        oldest.href.as_deref(),
        Some("https://github.com/BlackNBrownStudios/.dotfiles/pull/6012")
    );
    // The causes are its sublines, whole, so its Stats row does not say them again: its top
    // reason is the one that is no land failure, never worded "failed".
    let rows = stats(Some(&prs_piled(pipe(0.5))), &stages()).unwrap();
    let row = rows.iter().find(|r| r.key == "review").unwrap();
    assert_eq!(
        (row.reason.as_ref().map(|r| r.full()), row.reason_n),
        (Some("no PR found"), Some(2))
    );
    let drawn = serde_json::to_string(&r).unwrap();
    for never in ["a limit holds them", "sat ready too long"] {
        assert!(!drawn.contains(never), "{never}: {drawn}");
    }
    // NEGATIVE CONTROL: a pile no larger than the held cause leaves the head on up next.
    let mut p = prs_piled(pipe(0.5));
    let s = p.steps.iter_mut().find(|s| s.stage == "review").unwrap();
    s.out_24h = Some(11);
    let r = build(Some(&q), Some(p.clone()), &stages());
    assert_eq!(r.head.map(|h| h.key), Some("queued".into()));
    // NEGATIVE CONTROL: the widest gap on a step within its bound is a day's growth, no pile.
    let s = p.steps.iter_mut().find(|s| s.stage == "review").unwrap();
    (s.out_24h, s.score) = (Some(2), Some(0.5));
    let r = build(Some(&queue()), Some(p), &stages());
    assert_eq!(r.head, None);
}

#[test]
fn the_oldest_on_a_pr_with_no_pr_is_said_by_its_slug() {
    let mut q = with_prs(queue());
    q.items.push(Item {
        slug: "ar-0".into(),
        state: State::Review,
        review: Some("1969-12-27T00:00:00Z".into()),
        ..Item::default()
    });
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    let oldest = node_at(&r, "review").subs.last().unwrap();
    assert_eq!(
        (oldest.text.full(), oldest.href.as_deref()),
        ("oldest ar-0, 5.0d, no PR", None)
    );
}

#[test]
fn a_pile_in_running_names_no_owner() {
    let mut p = pipe(1.5);
    let w = p.steps.iter_mut().find(|s| s.stage == "running").unwrap();
    (w.in_24h, w.out_24h) = (Some(6), Some(1));
    let r = build(Some(&queue()), Some(p), &stages());
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.key.as_str()),
        ("Bottleneck: running, 24h in 6, out 1.", "running")
    );
    // NEGATIVE CONTROL: a hold on a link still heads the rail over any pile, neutral when a human set it.
    let hold = crate::settings_live::HoldRow {
        resource: "land".into(),
        by: "human".into(),
        ..Default::default()
    };
    let holds = Holds {
        rows: vec![hold],
        ..Holds::default()
    };
    let held = Stages::of(Ok(agent_core::stages::fixture()), &holds);
    let r = build(Some(&queue()), Some(prs_piled(pipe(0.5))), &held);
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.tone),
        ("Bottleneck: land held.", Level::Neutral)
    );
}
