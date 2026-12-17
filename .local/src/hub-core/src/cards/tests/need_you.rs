//! The Sessions card's Need you and the Needs you card's Sessions part: one number from one Home
//! (ar-8059).
use super::*;

#[test]
fn sessions_need_you_is_the_sessions_home_lists_not_the_needs_bucket() {
    let rows = vec![
        // Home lists it: its dialog or ask is a Needs you row.
        live("NEEDS", "a"),
        // Home does not: answered since the pass, or its ask is parked.
        live("NEEDS", "b"),
        // An ask of a session the pass calls working ("carrying on") is a row of Home's.
        live("WORKING", "c"),
        live("WORKING", "d"),
        SessionRow {
            machine: true,
            ..live("NEEDS", "shepherd")
        },
    ];
    let waits: HashSet<&str> = ["hub/a:1", "hub/c:1", "hub/shepherd:1"].into();
    let c = sessions(&rows, Ok(&waits));
    let figs = crate::widget_doc::figures(std::slice::from_ref(&c));
    assert_eq!(figs.get("sessions_need_you"), Some(&2));
    assert_eq!(figs.get("sessions_working"), Some(&1));
    assert_eq!(
        figs.get("sessions_other"),
        Some(&1),
        "the NEEDS row Home does not list"
    );
    assert_eq!(c.big, "4", "the shepherd is no live session of the card");
    let parts: usize = c
        .parts
        .iter()
        .map(|p| p.value.full().parse::<usize>().unwrap())
        .sum();
    assert_eq!(parts, 4, "every live session is in exactly one part");
    let first: Vec<_> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.level))
        .collect();
    assert_eq!(first, [("a", Level::Red), ("c", Level::Red)]);
    assert_eq!(c.lists[0].rows[1].sub, "p - need you");
}

#[test]
fn an_unread_home_leaves_need_you_unknown_never_the_bucket_count() {
    let rows = vec![live("NEEDS", "a"), live("WORKING", "b")];
    let c = sessions(&rows, Err("fleet-sessions: timed out"));
    let part = c.parts.iter().find(|p| p.label == "Need you").unwrap();
    assert_eq!(
        (part.value.full(), part.level),
        (crate::reading::NOT_READ, Level::Nodata)
    );
    let said = |c: &Card| c.lists[0].rows[0].text.clone();
    assert_eq!(said(&c), "Need you not read: fleet-sessions: timed out");
    assert_eq!((c.big.full(), c.level), ("2", Level::Warn));
    let figs = crate::widget_doc::figures(std::slice::from_ref(&c));
    assert_eq!(figs.get("sessions_need_you"), None, "no made-up count");
    // The parts that are known still publish (the shepherd reads sessions_working).
    assert_eq!(figs.get("sessions_working"), Some(&1));
    // The NEEDS row is unknown, never counted green as Other.
    assert_eq!(figs.get("sessions_other"), Some(&0));
    let green = c.bar.iter().find(|s| s.level == Level::Ok).map(|s| s.n);
    assert_eq!(green, Some(1), "only the working row is green");
    // Through the grid, a surface that passed no Home says the same.
    let g = grid(&Reads {
        sessions: Some(Ok(&rows)),
        ..Default::default()
    });
    let c = g.iter().find(|c| c.tab == "sessions").unwrap();
    assert_eq!(said(c), "Need you not read: Home not read");
}

#[test]
fn the_needs_you_card_and_the_sessions_card_read_one_number_from_one_home() {
    use serde_json::json;
    let state = json!({
        "sessions": [
            // at a dialog, no ask: a Your turn row
            {"target": "hub/a:1", "session_id": "a", "bucket": "NEEDS", "reason": "waiting on a prompt or permission"},
            // its one ask is parked: Home lists nothing for it
            {"target": "hub/b:1", "session_id": "b", "bucket": "NEEDS", "asks": 1, "parked_asks": 1},
            // working, and its pending ask is a Question row
            {"target": "hub/c:1", "session_id": "c", "bucket": "WORKING"},
            {"target": "hub/d:1", "session_id": "d", "bucket": "WORKING"},
            // the fleet's own, at a dialog: a Your turn row, and no session of the Sessions card
            {"target": "hub/s:1", "session_id": "s", "bucket": "NEEDS", "labels": ["shepherd"], "reason": "waiting on a prompt or permission"},
        ],
        "asks": [{"id": "q1", "project": "p", "kind": "question", "question": "Which?", "claude_session": "c", "created": 1}],
    });
    let home = crate::home::build(Some(&state), None, None, None, 100);
    let docs = state["sessions"].as_array().unwrap();
    let rows = crate::session_table::rows(docs, &Default::default(), &Default::default(), &[]);
    let waits = home.waiting_sessions();
    let part = |c: &Card, l: &str| {
        c.parts
            .iter()
            .find(|p| p.label == l)
            .map(|p| p.value.full().to_string())
    };
    let s = sessions(&rows, Ok(&waits));
    assert_eq!(part(&needs(&home), "Sessions").as_deref(), Some("2"));
    assert_eq!(part(&s, "Need you"), part(&needs(&home), "Sessions"));
    // Negative control: the raw NEEDS bucket would read 2 as well, but for a and b, not a and c.
    assert!(!waits.contains("hub/b:1") && waits.contains("hub/c:1"));
    let rows_for = |t: &str| {
        home.needs
            .iter()
            .filter(|n| n.target.as_deref() == Some(t))
            .count()
    };
    assert_eq!(
        rows_for("hub/s:1"),
        1,
        "the shepherd's dialog is a Needs you row"
    );
    assert!(
        !waits.contains("hub/s:1"),
        "and no session the Sessions card counts"
    );
}
