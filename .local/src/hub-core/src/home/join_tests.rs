//! A session's item is the one fleet-sessions wrote on its row, never one that shares its tmux name.
use super::*;
use crate::queue::{Item, Queue, State};
use serde_json::json;

const NOW: i64 = 1_793_898_000;

fn item(slug: &str, state: State, session: &str) -> Item {
    Item {
        slug: slug.into(),
        state,
        project: "p".into(),
        item_text: format!("Do {slug}."),
        session: Some(session.into()),
        ..Default::default()
    }
}

/// A session of `lab/repo-agent-1` waiting on a dialog in window `w`, working `item`.
fn waiting(w: u8, item: Value) -> Value {
    json!({"target": format!("lab/repo-agent-1:{w}"), "session_id": format!("sid-{w}"),
           "bucket": "NEEDS", "asks": 0, "idle_min": 3, "project": "repo",
           "reason": "waiting on a prompt or permission", "item": item})
}

fn needs(sessions: Value, asks: Value, items: Vec<Item>) -> (Vec<Need>, Vec<Running>) {
    let st = json!({"generated_epoch": NOW, "sessions": sessions, "asks": asks});
    let q = Queue {
        items,
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    (h.needs, running(&st, &q, None))
}

#[test]
fn a_reused_tmux_name_takes_no_item_of_the_session_before_it() {
    let old = || item("old", State::Review, "lab:repo-agent-1");
    let (n, _) = needs(json!([waiting(1, Value::Null)]), json!([]), vec![old()]);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].queue_item, None);
    assert_eq!(n[0].text, "waiting on a prompt or permission");
    // An item that has moved on is not the session's either.
    let moved = json!({"slug": "old", "is": "moved"});
    let (n, _) = needs(json!([waiting(1, moved)]), json!([]), vec![old()]);
    assert_eq!(n[0].queue_item, None);
    // NEGATIVE CONTROL: the item its row names is, whatever tmux session the item recorded.
    let own = json!({"slug": "own", "is": "own", "also": ["side"]});
    let items = vec![old(), item("own", State::Running, "lab:other")];
    let (n, _) = needs(json!([waiting(1, own)]), json!([]), items);
    assert_eq!(n[0].queue_item.as_deref(), Some("own"));
}

#[test]
fn two_windows_of_one_tmux_session_are_two_waits_with_an_item_each() {
    let two = json!([
        waiting(1, json!({"slug": "a", "is": "own"})),
        waiting(2, json!({"slug": "b", "is": "own", "also": ["c"]})),
    ]);
    // The queue lists c first: the row's first item still names the session.
    let items = || {
        ["a", "c", "b"]
            .map(|s| item(s, State::Running, "lab:repo-agent-1"))
            .to_vec()
    };
    let (n, run) = needs(two.clone(), json!([]), items());
    let mut ids: Vec<(&str, Option<&str>)> = n
        .iter()
        .map(|n| (n.id.as_str(), n.queue_item.as_deref()))
        .collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            ("lab/repo-agent-1:1", Some("a")),
            ("lab/repo-agent-1:2", Some("b"))
        ]
    );
    let at: Vec<(&str, Option<&str>)> = run
        .iter()
        .map(|r| (r.slug.as_str(), r.target.as_deref()))
        .collect();
    assert_eq!(
        at,
        [
            ("a", Some("lab/repo-agent-1:1")),
            ("c", Some("lab/repo-agent-1:2")),
            ("b", Some("lab/repo-agent-1:2"))
        ]
    );
    // An ask of the first window stands for that window alone: the second still waits.
    let ask = json!([{"id": "a1", "project": "repo", "question": {"role": "note", "text": "Which?"},
                      "claude_session": "sid-1", "created": NOW - 60}]);
    let (n, _) = needs(two, ask, items());
    let mut ids: Vec<&str> = n.iter().map(|n| n.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["a1", "lab/repo-agent-1:2"]);
}

#[test]
fn a_stalled_session_never_stands_for_an_item_another_works() {
    let on = |w: u8, bucket: &str| {
        let mut s = waiting(w, json!({"slug": "a", "is": "own"}));
        s["bucket"] = json!(bucket);
        s
    };
    let a = || vec![item("a", State::Running, "lab:repo-agent-1")];
    let (_, run) = needs(json!([on(1, "STALLED"), on(2, "WORKING")]), json!([]), a());
    assert_eq!(run[0].target.as_deref(), Some("lab/repo-agent-1:2"));
    // NEGATIVE CONTROL: with no other, the stalled one is its session.
    let (_, run) = needs(json!([on(1, "STALLED")]), json!([]), a());
    assert_eq!(run[0].target.as_deref(), Some("lab/repo-agent-1:1"));
}
