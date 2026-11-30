//! A direct filer's non-fault `#low` row goes to the outbox for inbox-triage to judge.

use super::{add_as, ids, ok, outbox, Home};

#[test]
fn a_direct_filers_non_fault_low_row_goes_to_the_outbox_to_be_judged() {
    let h = Home::new("judged-low");
    let run = |name: &str, flags: &[&str], text: &str| {
        add_as(&h, &[("AGENTCTL_NAME", name)], flags, text)
    };
    // A `#low` upkeep row from a runner on agent_direct_filers waits for inbox-triage.
    let o = run(
        "fleet-bench",
        &["--why", "upkeep"],
        "chore(lessons): fold two lessons #size/s",
    );
    assert_eq!(
        o.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(ids(&h.board()).is_empty(), "{}", h.board());
    let ob = outbox(&h);
    assert!(
        ob.contains("#from/fleet-bench chore(lessons): fold two lessons") && ob.contains("#low"),
        "{ob}"
    );
    // NEGATIVE CONTROLS: a fault at #low, a row above low, the human's want, and triage's own
    // filing all write the row now.
    ok(&run(
        "fleet-bench",
        &["--why", "minor-fault"],
        "fix(ci): a flake in a non-required job #size/s",
    ));
    ok(&run(
        "fleet-bench",
        &["--why", "fault"],
        "fix(ci): a fault with a named benefit #size/s",
    ));
    ok(&run(
        "ask-sweep",
        &["--want", "ask", "--why", "upkeep"],
        "chore(ask): the person asked for this tidy-up #size/s",
    ));
    ok(&run(
        "inbox-triage",
        &["--why", "upkeep"],
        "chore(cfg): a row triage already judged #size/s",
    ));
    assert_eq!(ids(&h.board()).len(), 4, "{}", h.board());
}

#[test]
fn a_judged_key_is_not_proposed_again_while_triage_may_have_dropped_it() {
    let h = Home::new("judged-key");
    let go = |key: &str| {
        add_as(
            &h,
            &[("AGENTCTL_NAME", "fleet-bench")],
            &["--why", "upkeep", "--key", key],
            "chore(lessons): fold two lessons #size/s",
        )
    };
    assert!(String::from_utf8_lossy(&go("check(lesson): a").stdout).starts_with("inboxed:"));
    // The line leaves the outbox (triage dropped it); the same key is not written again.
    let again = go("check(lesson): a");
    assert_eq!(again.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&again.stdout).starts_with("inboxed earlier:"),
        "{}",
        String::from_utf8_lossy(&again.stdout)
    );
    // NEGATIVE CONTROL: another key is a new proposal.
    assert!(String::from_utf8_lossy(&go("check(lesson): b").stdout).starts_with("inboxed:"));
}
