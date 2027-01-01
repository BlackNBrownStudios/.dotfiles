//! The end of a landing whose red base holds its PR: one read, no wait, and the item left to dispatch.

use super::queue_end::{landing, world, PARK};
use crate::land::gate::Stop;
use crate::land::run::tests::{HANDED, HANDOFF, REFUSED};
use fleet_base::EX_TEMPFAIL;

const WHY: &str = "main is red on the test above and #42 does not fix it";
const HELD: Stop = Stop::Exit(6);

/// The stamp dispatch reads: this head, this host, the red base.
fn stamp() -> String {
    format!(
        "agent-queue set ship headless_land=0123456789abcdef {} red main",
        fleet_store::hosts::short_name()
    )
}

#[test]
fn a_dispatched_session_stamps_its_item_hands_it_off_and_exits_6() {
    let w = world("ship");
    w.s.ok(&stamp(), "").ok(HANDOFF, HANDED);
    assert_eq!(landing(&w.s, false).held_on_red(WHY), Err(HELD));
    // stamped before the hand-off ends the session, and nothing else: no enqueue, no wait
    let log = w.s.log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(
        log[0].contains(&stamp()) && log[1].contains(HANDOFF),
        "{log:?}"
    );
    assert!(w.s.sleeps().is_empty());
    let note = std::fs::read_to_string(w.store.0.join("handoffs/ship-land-o-r-42.md")).unwrap();
    assert!(
        note.starts_with("# ship: landing #42 (o/r#42) handed off while main is red\n"),
        "{note}"
    );
}

#[test]
fn a_landing_by_hand_or_a_refused_handoff_parks_the_item_stamped() {
    for (session, handoffs) in [("", 0), ("ship", 1)] {
        let w = world(session);
        w.s.on(HANDOFF, 2, "", REFUSED)
            .ok(&stamp(), "")
            .ok(PARK, "");
        assert_eq!(landing(&w.s, false).held_on_red(WHY), Err(HELD));
        assert_eq!(
            (w.s.count(HANDOFF), w.s.count(&stamp()), w.s.count(PARK)),
            (handoffs, 1, 1)
        );
    }
}

/// A headless landing's item is in review already: the stamp alone says why it ended.
#[test]
fn an_item_in_review_is_stamped_and_not_moved() {
    let w = world("other");
    w.s.ok(&stamp(), "");
    let mut l = landing(&w.s, false);
    l.c.it = fleet_base::json::parse(r#"{"slug":"ship","state":"review"}"#).unwrap();
    assert_eq!(l.held_on_red(WHY), Err(HELD));
    assert_eq!((w.s.count(&stamp()), w.s.count("agent-queue move")), (1, 0));
}

/// Dispatch lands no item from these, so the landing is run again by whoever ran it.
#[test]
fn a_landing_dispatch_cannot_finish_exits_75_and_writes_nothing() {
    for (case, partial, item, state) in [
        ("partial", true, "ship", "running"),
        ("queued", false, "ship", "queued"),
        ("done", false, "ship", "done"),
        ("no item", false, "", ""),
    ] {
        let w = world("ship");
        let mut l = landing(&w.s, partial);
        l.c.item = item.into();
        l.c.it = fleet_base::json::parse(&format!(r#"{{"state":"{state}"}}"#)).unwrap();
        assert_eq!(l.held_on_red(WHY), Err(Stop::Exit(EX_TEMPFAIL)), "{case}");
        assert!(w.s.log().is_empty(), "{case}: {:?}", w.s.log());
    }
}

/// With no stamp dispatch would read the head as one whose run ended unsaid and open a lander, so it is not left to it.
#[test]
fn a_stamp_that_does_not_write_leaves_the_landing_to_be_run_again() {
    let w = world("ship");
    w.s.on(&stamp(), 1, "", "agent-queue: the store is read-only");
    assert_eq!(
        landing(&w.s, false).held_on_red(WHY),
        Err(Stop::Exit(EX_TEMPFAIL))
    );
    assert_eq!(w.s.count(HANDOFF), 0);
}
