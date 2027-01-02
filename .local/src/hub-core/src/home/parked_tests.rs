//! Needs you counts every open ask once: Question or Parked.
use super::*;
use serde_json::json;

#[test]
fn every_pending_ask_is_in_exactly_one_needs_you_part() {
    let pending = json!([
        // act now: unlevelled, critical, and an approval the judge did not level (or levelled critical)
        {"id": "q1", "project": "repo", "question": "Unlevelled?", "kind": "question", "created": 1},
        {"id": "q2", "project": "repo", "question": "Critical?", "kind": "question",
         "judge_level": "critical", "created": 1},
        {"id": "q3", "project": "repo", "question": "Approve?", "kind": "approval", "created": 1},
        // levelled below critical, so they can wait; d2 is one back from a park (`parked_until` empty again)
        {"id": "d1", "project": "repo", "question": "Fleet level?", "kind": "question",
         "judge_level": "fleet", "created": 1},
        {"id": "d2", "project": "repo", "question": "Back from park?", "kind": "question",
         "judge_level": "repo", "parked_until": "", "created": 1},
        {"id": "d3", "project": "repo", "question": "Approve a low-level change?", "kind": "approval",
         "judge_level": "self", "created": 1},
        // an audit is no wait at all
        {"id": "x1", "project": "repo", "question": "Audit", "kind": "question",
         "judge_level": "fleet", "audit_of": "d1", "created": 1},
    ]);
    let parked = json!([
        {"id": "p2", "project": "repo", "question": "Later?", "parked_until": "2026-12-12T08:00:00Z"},
        {"id": "p1", "project": "repo", "question": "Sooner?", "parked_until": "2026-12-09T08:00:00Z"},
    ]);
    let st = json!({"sessions": [], "asks": pending, "parked": parked});
    let open = pending.as_array().unwrap().len() - 1 + parked.as_array().unwrap().len();
    let h = build(Some(&st), None, None, None, 100);
    let ids = |l: &[Need]| {
        let mut v: Vec<_> = l.iter().map(|n| n.id.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(
        ids(&h.needs),
        ["d1", "d2", "d3", "q1", "q2", "q3"],
        "every pending ask, whatever its level"
    );
    assert!(
        h.needs[..3].iter().all(|n| !n.can_wait()) && h.needs[3..].iter().all(Need::can_wait),
        "the ones that can wait come last"
    );
    assert_eq!(
        h.parked.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["p1", "p2"],
        "soonest back first"
    );
    assert_eq!(h.parked_next().as_deref(), Some("Dec 9"));
    let parts = h.parts();
    assert!(parts.contains(&(PARKED, 2)), "{parts:?}");
    let in_parts = h.split().iter().map(|(_, n)| n).sum::<usize>() + h.parked.len();
    assert_eq!(in_parts, open, "{parts:?}");
    // The headline is every open ask but the parked ones.
    assert_eq!(h.waiting().count, 6);
    let v = serde_json::to_value(&h).unwrap();
    assert_eq!(v["parked"].as_array().map(Vec::len), Some(2), "{v}");
}

#[test]
fn a_parked_ask_with_no_date_never_sets_the_next_return() {
    let st = json!({"sessions": [], "asks": [], "parked": [
        {"id": "p0", "project": "repo", "question": "No date?", "parked_until": ""},
        {"id": "p1", "project": "repo", "question": "Dated?", "parked_until": "2026-12-09T08:00:00Z"},
    ]});
    let h = build(Some(&st), None, None, None, 100);
    assert_eq!(h.parked.len(), 2);
    assert_eq!(h.parked_next().as_deref(), Some("Dec 9"));
    assert_eq!(Home::default().parked_next(), None);
}

#[test]
fn an_approval_the_judge_will_answer_is_no_row_of_the_humans() {
    let mut st = state();
    let ask = |id: &str, judge: &str| {
        json!({"id": id, "project": "repo", "question": "Approve?", "kind": "approval",
            "recommend": "approve", "judge": judge, "created": 1})
    };
    st["asks"] = json!([
        ask("armed", "take-recommend"),
        ask("theirs", "human"),
        ask("unjudged", ""),
    ]);
    let h = build(Some(&st), None, None, None, NOW);
    let human = |id: &str| {
        let n = h.needs.iter().find(|n| n.id == id).expect(id);
        n.score.as_ref().expect(id).human
    };
    assert!(!human("armed"));
    assert!(human("theirs") && human("unjudged"));
}
