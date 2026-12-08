//! What counts as waiting on the human: the one headline and its parts.

use super::*;
use serde_json::json;

#[test]
fn a_sheet_row_needs_the_human_unless_it_is_an_epic_the_agents_or_not_open() {
    let open = |ty: &str, priority: &str| sheet("tr-1", "human", ty, priority, "2026-11-01");
    // Any open human-lane row waits, whatever its type or priority: the row, not the word, decides.
    for ty in ["run", "decide", "check", "fix", "feat", "nope"] {
        for priority in ["urgent", "high", "normal", "low", ""] {
            assert!(needs_the_human(&open(ty, priority)), "{ty} #{priority}");
        }
    }
    // Negative controls: an epic, an agent-owned row, a started row and the agent's lane.
    assert!(!needs_the_human(&open("epic", "urgent")));
    assert!(!needs_the_human(&owned_by_agent()));
    let mut human_owned = open("run", "urgent");
    human_owned.owner = Some("human".into());
    assert!(needs_the_human(&human_owned));
    let mut doing = open("run", "urgent");
    doing.state = "doing".into();
    assert!(!needs_the_human(&doing));
    assert!(!needs_the_human(&sheet(
        "ar-1",
        "agent",
        "run",
        "urgent",
        "2026-11-01"
    )));
}

/// The one count: every open ask and every open human-sheet row, nothing hidden. A decision (a
/// batchable pending ask), a parked ask and a sheet row of any priority are in the headline, and
/// the parts add up to it.
#[test]
fn the_headline_counts_every_open_item_and_its_parts_add_up_to_it() {
    let mut st = state();
    st["asks"] = json!([
        {"id": "a1", "project": "repo", "question": "Critical?", "kind": "question",
         "judge_level": "critical", "created": 1793894400},
        {"id": "a2", "project": "repo", "question": "Fleet level?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
    ]);
    st["parked_asks_list"] = json!([
        {"id": "p1", "project": "repo", "question": "Later?", "kind": "question"},
        {"id": "p2", "project": "repo", "question": "Later too?", "kind": "question"},
        // An audit reviews an answer and lists nothing, parked or not.
        {"id": "p3", "project": "repo", "question": "Audit", "kind": "question", "audit_of": "a0"},
    ]);
    let h = build(Some(&st), None, Some(&board()), None, NOW);
    assert_eq!(h.parked, 2, "an audit is not a parked decision");
    assert_eq!(h.decisions.len(), 1);
    let sheet_rows = h.needs.iter().filter(|n| n.kind == Kind::Sheet).count();
    assert_eq!(
        sheet_rows, 7,
        "tr-50, tr-51, tr-117, tr-38, tr-120, tr-119, tr-121"
    );
    let w = h.waiting();
    assert_eq!(w.count, h.needs.len() + h.decisions.len() + h.parked);
    // Each share the headline holds is a part: the kinds, the decisions and the parked asks.
    let parts = h.parts();
    let kinds: usize = h.split().iter().map(|(_, n)| n).sum();
    assert_eq!(kinds, h.needs.len());
    assert!(parts.contains(&(DECISIONS, 1)) && parts.contains(&(PARKED, 2)));
    let shares: usize = parts
        .iter()
        .filter(|(l, _)| *l != ONLY_YOU && *l != SESSIONS)
        .map(|(_, n)| n)
        .sum();
    assert_eq!(shares, w.count, "{parts:?}");
    // Negative control: with no parked read and no decision, neither share is counted.
    let mut bare = st.clone();
    bare.as_object_mut().unwrap().remove("parked_asks_list");
    bare["asks"] = json!([]);
    let h = build(Some(&bare), None, None, None, NOW);
    assert_eq!((h.parked, h.decisions.len()), (0, 0));
    assert_eq!(h.waiting().count, h.needs.len());
}
