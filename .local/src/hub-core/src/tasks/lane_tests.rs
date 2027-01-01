use super::tests::w;
use super::*;

/// nc-160: an open human row goes to the AI lane by its id, and only from the human sheet.
#[test]
fn a_human_row_goes_to_the_ai_lane_by_its_id() {
    let lane = |id: &str| Verb::Lane { id: id.into() };
    assert_eq!(
        argv(&w("human", lane(" nc-160 "))).unwrap()[5..],
        ["owner", "--", "nc-160", "agent"]
    );
    assert!(
        argv(&w("agent", lane("nc-160"))).is_err(),
        "a row on the agent board is there already"
    );
    for bad in ["", "--all", "ucp-819-hurt-grunts", "abcde-1"] {
        assert!(argv(&w("human", lane(bad))).is_err(), "{bad:?}");
    }
    let audit = w("human", lane("nc-160")).audit_entry("me", "web");
    assert_eq!(audit.verb, "board.lane-moved");
    // The button: an open human row with an id, never an agent row, a closed row or one with no id.
    let row = |owner: &str, state: &str, id: Option<&str>| Row {
        wire: board_feed::Row {
            owner: Some(owner.into()),
            state: state.into(),
            id: id.map(str::to_string),
            ..Default::default()
        },
        ..Row::default()
    };
    assert!(row("human", "open", Some("nc-160"))
        .actions()
        .contains(&ACTION_LANE));
    assert!(row("human", "doing", Some("nc-160"))
        .actions()
        .contains(&ACTION_LANE));
    for r in [
        row("agent", "open", Some("nc-160")),
        row("human", "done", Some("nc-160")),
        row("human", "open", None),
    ] {
        assert!(!r.actions().contains(&ACTION_LANE), "{r:?}");
    }
}
