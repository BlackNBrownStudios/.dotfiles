//! The end of a landing whose PR its base's merge queue holds: exit 6, no wait, and the item left to dispatch.

use super::super::tests::{scripted, HANDED, HANDOFF, PR_MERGE, REFUSED};
use super::super::Land;
use crate::land::gate::Stop;
use crate::land::queue::enqueue::HEAD;
use crate::land::queue::QUEUED;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

const PARTIAL: &str = "agent-queue set ship partial=yes";
const STAMP: &str = "agent-queue set ship headless_land=0123456789abcdef ";
pub(super) const PARK: &str = "agent-queue move ship review --if running";
const RUNNING: &str = r#"{"slug":"ship","state":"running"}"#;

/// A landing's world: the held script and the handoffs store.
pub(super) struct World {
    pub(super) s: Script,
    pub(super) store: Scratch,
}

/// A queue base that takes the PR, in a session whose own item is SESSION.
pub(super) fn world(session: &str) -> World {
    let (s, store) = (Script::new(), Scratch::new("queue-end-store"));
    s.on(PR_MERGE, QUEUED, "", "");
    s.env("AGENT_STORE_DIR", &store.0.display().to_string())
        .env("AGENT_QUEUE_ITEM", session)
        .env("CLAUDE_CODE_SESSION_ID", "");
    World { s, store }
}

/// Item ship's landing of o/r#42 at HEAD on a queue base, run as `agent-land 42 --item ship`.
pub(super) fn landing(s: &Script, partial: bool) -> Land {
    let mut l = scripted(s, "queue yes");
    l.argv = fleet_base::call::strs(&["42", "--item", "ship"]);
    (l.c.item, l.c.pr_ref, l.c.head) = ("ship".into(), "o/r#42".into(), HEAD.into());
    l.c.it = fleet_base::json::parse(RUNNING).unwrap();
    l.c.method = "--squash".into();
    l.c.partial = partial;
    l
}

/// #6891's session waited 2h on the queue (ar-11411); a landing now asks once and ends.
#[test]
fn a_dispatched_session_hands_its_item_off_at_once_awaiting_the_pr_and_exits_6() {
    let w = world("ship");
    w.s.ok(HANDOFF, HANDED);
    assert_eq!(landing(&w.s, false).merge(), Err(Stop::Exit(QUEUED)));
    // enqueued once, and left in the queue: no dequeue, no disarm, no read of the PR's state, no wait
    assert_eq!((w.s.count(PR_MERGE), w.s.count(HANDOFF)), (1, 1));
    assert_eq!(w.s.log().len(), 2, "{:?}", w.s.log());
    assert!(w.s.sleeps().is_empty());
    let note = std::fs::read_to_string(w.store.0.join("handoffs/ship-land-o-r-42.md")).unwrap();
    assert!(
        note.starts_with("# ship: landing #42 (o/r#42) handed off in its merge queue\n"),
        "{note}"
    );
    assert!(note.contains("\n    agent-land 42 --item ship\n"), "{note}");
}

/// The run that records the merge has only the item to read, so the phase this one was given is kept there.
#[test]
fn a_landings_plan_and_phase_are_kept_on_the_item_before_it_is_handed_off() {
    let w = world("ship");
    let flags = r"agent-queue set ship land_flags=--plan /p/x.md --phase P2\ the\ gate";
    w.s.ok(flags, "").ok(HANDOFF, HANDED);
    let mut l = landing(&w.s, false);
    (l.c.plan, l.c.phase) = ("/p/x.md".into(), "P2 the gate".into());
    assert_eq!(l.merge(), Err(Stop::Exit(QUEUED)));
    let log = w.s.log();
    let at = |what: &str| log.iter().position(|l| l.contains(what)).unwrap();
    assert!(at(flags) < at(HANDOFF), "{log:?}");
}

/// A landing by hand, or by another session, never closes a window: its item waits in review for dispatch, stamped so
/// the merge is agent-land's to record.
#[test]
fn a_landing_by_hand_parks_its_item_stamped_for_dispatch_and_exits_6() {
    let w = world("");
    w.s.ok(STAMP, "").ok(PARK, "");
    assert_eq!(landing(&w.s, false).merge(), Err(Stop::Exit(QUEUED)));
    assert_eq!((w.s.count(STAMP), w.s.count(PARK)), (1, 1));
    assert_eq!(w.s.count(HANDOFF), 0);
    // one in review already (a headless landing, a reviewer's) is stamped and not moved
    let w = world("other");
    w.s.ok(STAMP, "");
    let mut l = landing(&w.s, false);
    l.c.it = fleet_base::json::parse(r#"{"slug":"ship","state":"review"}"#).unwrap();
    assert_eq!(l.merge(), Err(Stop::Exit(QUEUED)));
    assert_eq!((w.s.count(STAMP), w.s.count("agent-queue move")), (1, 0));
}

#[test]
fn a_handoff_agent_queue_refuses_parks_the_item_the_same_way() {
    let w = world("ship");
    w.s.on(HANDOFF, 2, "", REFUSED).ok(STAMP, "").ok(PARK, "");
    assert_eq!(landing(&w.s, false).merge(), Err(Stop::Exit(QUEUED)));
    assert_eq!(
        (w.s.count(HANDOFF), w.s.count(STAMP), w.s.count(PARK)),
        (1, 1, 1)
    );
}

/// ar-11411: a PR merged with partial: unset closes an item that still has a PR to land. The rest of its PRs only its own
/// session knows, so the item stays with it, dispatched or not.
#[test]
fn a_partial_landing_records_partial_and_keeps_its_item() {
    for session in ["", "ship"] {
        let w = world(session);
        w.s.ok(PARTIAL, "");
        assert_eq!(landing(&w.s, true).merge(), Err(Stop::Exit(QUEUED)));
        assert_eq!((w.s.count(PARTIAL), w.s.count(STAMP)), (1, 0));
        assert_eq!(w.s.count("agent-queue move") + w.s.count(HANDOFF), 0);
    }
}
