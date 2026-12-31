//! The registry's row actions on each state (the pipeline's `actions`).

use super::tests::fresh;

#[test]
fn each_state_carries_the_registrys_row_actions() {
    let r = fresh();
    let at = |k: &str| r.actions.get(k).map(Vec::as_slice).unwrap_or_default();
    assert_eq!(
        at("review"),
        [
            "item-requeue",
            "hold-repo",
            "item-comment",
            "item-cancel",
            "item-link"
        ]
    );
    // A done item's run is over: agent-queue comment refuses it, so Comment is on no done row.
    assert_eq!(at("done"), ["item-reopen", "item-link"]);
    assert_eq!(
        at("queued"),
        [
            "dispatch-start",
            "item-return",
            "item-comment",
            "item-cancel",
            "item-link"
        ]
    );
    // Every state `agent-queue drop` takes (the `cancelled` exit) is cancelled from its opened
    // row (P6, ar-7774).
    let reg = agent_core::stages::fixture();
    let exit = reg.exits.iter().find(|e| e.id == "cancelled").unwrap();
    for st in &exit.from {
        assert!(
            at(st).iter().any(|a| a == "item-cancel"),
            "{st} has no Cancel"
        );
    }
}

// One rule for what an opened item offers, read by both hubs (ar-12637): Reopen only on a failed
// close, and Wire to task only on an item with no board row, which agent-queue link refuses.
#[test]
fn an_item_offers_reopen_only_when_failed_and_wiring_only_without_a_row() {
    use crate::queue::{Item, State};
    let by = fresh().actions;
    let item = |state, status: Option<&str>, row: Option<&str>, from: Option<&str>| Item {
        slug: "ar-1".into(),
        state,
        status: status.map(String::from),
        row_id: row.map(String::from),
        from: from.map(String::from),
        ..Item::default()
    };
    let at = |i: &Item| super::items::actions(&by, i);
    assert_eq!(
        at(&item(State::Done, Some("ok"), None, None)),
        ["item-link"]
    );
    assert_eq!(
        at(&item(State::Done, Some("failed"), None, Some("human"))),
        ["item-reopen", "item-link"]
    );
    for (row, from) in [
        (Some("agent-runtime:ar-9"), None),
        (None, Some("board:agent-runtime:ar-9")),
    ] {
        let wired = at(&item(State::Review, None, row, from));
        assert!(!wired.iter().any(|a| a == "item-link"), "{wired:?}");
        assert!(wired.iter().any(|a| a == "item-cancel"), "{wired:?}");
    }
    assert_eq!(
        at(&item(State::Review, None, Some(""), Some("board:")))
            .last()
            .map(String::as_str),
        Some("item-link"),
        "an empty row names none"
    );
}
