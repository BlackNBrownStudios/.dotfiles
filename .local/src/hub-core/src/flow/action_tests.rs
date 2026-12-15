//! The registry's row actions on each state (flow.json's `actions`).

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
    // Waiting is running's part, not a node, and still carries its own (P6, ar-7774): every state
    // `agent-queue cancel` takes (the `cancelled` exit) is cancelled from its opened row.
    assert!(r.node("waiting").is_none());
    assert_eq!(at("waiting"), ["item-comment", "item-cancel", "item-link"]);
    let reg = agent_core::stages::fixture();
    let exit = reg.exits.iter().find(|e| e.id == "cancelled").unwrap();
    for st in &exit.from {
        assert!(
            at(st).iter().any(|a| a == "item-cancel"),
            "{st} has no Cancel"
        );
    }
}
