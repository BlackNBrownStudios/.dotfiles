//! The promote link's facts, from the snapshot's `promote_24h`.

use super::*;

/// The facts the promote link draws when its stage carries `promote` (plan
/// why-doesnt-promotehave-any-gentle-graham).
fn promote_facts(promote: Option<crate::pipeline::PromoteDay>) -> Vec<String> {
    let mut p = pipe(0.5);
    p.stages
        .iter_mut()
        .find(|s| s.stage == "promote")
        .unwrap()
        .promote_24h = promote;
    lines(&link_at(&build(Some(&queue()), Some(p), &stages()), "promote").facts)
}

/// A busy promote day off the holder's record: counts, two boards, a held and a refused reason.
fn busy_promote_day() -> crate::pipeline::PromoteDay {
    use crate::pipeline::{BoardCount, PromoteDay, PromoteWhy};
    let board = |project: &str, n| BoardCount {
        project: project.into(),
        n,
    };
    let why = |action: &str, why: &str, n| PromoteWhy {
        state: action.into(),
        why: Shown::note(why),
        n,
    };
    PromoteDay {
        promoted: 279,
        held: 2,
        refused: 1,
        last_min: Some(27.0),
        by_board: vec![board("agent-runtime", 118), board("trader", 21)],
        why_top: vec![
            why("held", "promote since 14:12 by human", 2),
            why("refused", "row uc-45: already worked", 1),
        ],
        low_water: Some(500),
        queued: Some(90),
        lease_holder: Some("razer-laptop".into()),
    }
}

/// The promote link says what it promoted, held and refused, when and where it last ran, the
/// boards it took from, the queue against the low water and why rows waited.
#[test]
fn promote_says_what_it_moved_where_it_runs_and_why_rows_waited() {
    let facts = promote_facts(Some(busy_promote_day()));
    let has = |f: &str| facts.iter().any(|x| x == f);
    assert!(
        has("Promoted 24h: 279, rows held 2, refused 1"),
        "{facts:?}"
    );
    assert!(has("Last promoted: 27m ago"), "{facts:?}");
    assert!(has("Runs on the lease holder: razer-laptop"), "{facts:?}");
    assert!(has("By board: agent-runtime 118, trader 21"), "{facts:?}");
    assert!(
        has("Queued: 90") && has("Low water: 500: each pass tops the runnable queue up to it"),
        "{facts:?}"
    );
    assert!(has("Held 2: promote since 14:12 by human"), "{facts:?}");
    assert!(has("Refused 1: row uc-45: already worked"), "{facts:?}");
}

/// An unread queue, setting or block each say so, never a blank box.
#[test]
fn promote_says_each_unread_source() {
    use crate::pipeline::PromoteDay;
    let no_queue = PromoteDay {
        queued: None,
        ..busy_promote_day()
    };
    assert!(promote_facts(Some(no_queue))
        .iter()
        .all(|f| !f.starts_with("Queued")));
    let unread = PromoteDay {
        low_water: None,
        ..busy_promote_day()
    };
    assert!(promote_facts(Some(unread))
        .iter()
        .any(|f| f == "Low water: not read (settings dispatch.LOW_WATER)"));
    assert!(promote_facts(None)
        .iter()
        .any(|f| f == "Promote counts: not read (fleet-bench promote_24h)"));
}

/// NEGATIVE CONTROL: a quiet day says none, with no board, reason or last-promoted lines.
#[test]
fn promote_quiet_day_says_none() {
    let facts = promote_facts(Some(crate::pipeline::PromoteDay::default()));
    assert!(facts.iter().any(|f| f == "Promoted 24h: none"), "{facts:?}");
    assert!(
        !facts.iter().any(|f| f.starts_with("By board")
            || f.starts_with("Held")
            || f.starts_with("Last")
            || f.starts_with("Runs")),
        "{facts:?}"
    );
}

/// A starve line is said on its own entry, which starts open while nothing piles up; it is not
/// the head (ar-10157).
#[test]
fn a_rows_starve_is_said_on_promote_and_an_item_starve_on_dispatch() {
    use crate::queue_verdict::tests::judge;
    let said = |r: &Rail, k: &str| -> Vec<String> {
        let l = link_at(r, k);
        l.said.iter().map(|s| s.line.full().to_string()).collect()
    };
    let mut q = queue();
    q.verdict = Some(judge(&[
        "watch_queue_starved.tripped=1",
        "summary_dispatch.starve_rows=13",
    ]));
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    assert_eq!(r.head, None);
    assert_eq!(
        said(&r, "promote"),
        ["13 board row(s) stuck: unowned two passes with no route move, or on a gate that never clears. Run fleet-dispatch row-state --dry-run."]
    );
    assert_eq!(r.open_key, "promote");
    assert!(link_at(&r, "dispatch").said.is_empty());
    // NEGATIVE CONTROL: an urgent item that sat ready is still dispatch's.
    q.verdict = Some(judge(&[
        "watch_queue_starved.tripped=1",
        "summary_dispatch.starve_item=1",
    ]));
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    assert_eq!(
        said(&r, "dispatch")[0],
        "An urgent or high item sat ready too long, and nothing started it. Run agentctl start fleet-dispatch, then read its verdicts."
    );
    assert_eq!(r.open_key, "dispatch");
    assert!(link_at(&r, "promote").said.is_empty());
}
