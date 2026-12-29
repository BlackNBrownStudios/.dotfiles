//! The merge queue wait's hand-off (ar-11411): a dispatched session whose queue wait passes HANDOFF_AFTER hands its item
//! off awaiting the PR and exits 6, the PR left in the queue to merge with no session waiting. The pr-merge op exits 6 at
//! its `--handoff` (its stall stamp and wait are tested in `land::queue`); this is the landing around it. These were
//! agent_land_merge_queue.bats cases, which ran the agent-land binary with an agent-queue stub and AGENT_LAND_CLOCK.

use super::super::handoff::HANDED_OFF;
use super::super::tests::scripted;
use super::super::Land;
use crate::land::gate::Stop;
use crate::land::queue::waits::HEAD;
use crate::test_util::calls::Script;
use crate::test_util::Scratch;
use std::time::{Duration, Instant};

const PR_MERGE: &str = "agent-land-store pr-merge";
const PR_VIEW: &str = "agent-land-store pr-view";
const HANDOFF: &str = "agent-queue handoff";
const PARTIAL: &str = "agent-queue set ship partial=yes";
const RECORD: &str = "ingest record --stage land --action land-failed";
const TOP: &str = "git rev-parse --show-toplevel";
const HANDED: &str = "ship: handed off (1 of 2) to wait on o/r#42 in review\n";
const REFUSED: &str =
    "agent-queue: ship has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session\n";
const RED: &str =
    "#42 left main's merge queue unmerged (failed status checks; run 9, failed: bats (3))";

/// A landing's world: the held script, the handoffs store, and a checkout top with no landing wrapper.
struct World {
    s: Script,
    store: Scratch,
    _top: Scratch,
}

/// A queue base whose pr-merge op answers each of OPS (exit, stderr) in order, the last repeating, in a session whose
/// own item is SESSION.
fn world(session: &str, ops: &[(i32, &str)]) -> World {
    let (s, store, top) = (
        Script::new(),
        Scratch::new("queue-handoff-store"),
        Scratch::new("queue-handoff-top"),
    );
    for (rc, err) in ops {
        s.on(PR_MERGE, *rc, "", err);
    }
    s.ok(PR_VIEW, "MERGED")
        .ok(TOP, &top.0.display().to_string());
    s.env("AGENT_STORE_DIR", &store.0.display().to_string())
        .env("AGENT_QUEUE_ITEM", session);
    World {
        s,
        store,
        _top: top,
    }
}

/// Item ship's landing of o/r#42 at HEAD on a queue base, run as `agent-land 42 --item ship`, HANDOFF_AFTER 4, that
/// has waited 5 s by the merge: past it in the queue wait, as the bats clock file read from the red-main step on.
fn landing(s: &Script, partial: bool) -> Land {
    let mut l = scripted(s, "queue yes");
    l.argv = crate::call::strs(&["42", "--item", "ship"]);
    (l.c.item, l.c.pr_ref, l.c.head) = ("ship".into(), "o/r#42".into(), HEAD.into());
    l.c.method = "--squash".into();
    l.c.partial = partial;
    l.k.handoff_after = 4;
    l.t0 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
    l
}

/// The pr-merge op's lines.
fn merges(s: &Script) -> Vec<String> {
    s.log()
        .into_iter()
        .filter(|l| l.starts_with(PR_MERGE))
        .collect()
}

/// The value of FLAG in LINE.
fn flag<'a>(line: &'a str, flag: &str) -> Option<&'a str> {
    let mut words = line.split(' ');
    words.find(|w| *w == flag)?;
    words.next()
}

/// ar-11411: the queue wait ran inside one store call to its 3600s cap and exited 1, so #6891's session re-ran it 2h.
#[test]
fn a_dispatched_sessions_queue_wait_past_handoff_after_hands_its_item_off_awaiting_the_pr_and_exits_6_ar_11411(
) {
    let w = world("ship", &[(HANDED_OFF, "")]);
    w.s.ok(HANDOFF, HANDED);
    assert_eq!(landing(&w.s, false).merge(), Err(Stop::Exit(HANDED_OFF)));
    // enqueued once, told the seconds left to HANDOFF_AFTER (4 - 5), and left in the queue: no dequeue, no disarm
    let m = merges(&w.s);
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(flag(&m[0], "--handoff"), Some("-1"), "{}", m[0]);
    assert_eq!(flag(&m[0], "--item"), Some("ship"), "{}", m[0]);
    assert!(
        m[0].contains(" --queue ") && m[0].ends_with(HEAD),
        "{}",
        m[0]
    );
    assert_eq!(w.s.count("pr-dequeue") + w.s.count("pr-disarm"), 0);
    let note = w.store.0.join("handoffs/ship-land-o-r-42.md");
    let asked: Vec<String> =
        w.s.log()
            .into_iter()
            .filter(|l| l.contains(HANDOFF))
            .collect();
    assert_eq!(asked.len(), 1);
    let want = format!(
        "{HANDOFF} ship --note {} --await o/r#42 --dir ",
        note.display()
    );
    assert!(asked[0].starts_with(&want), "{}", asked[0]);
    let n = std::fs::read_to_string(note).unwrap();
    assert!(
        n.starts_with(
            "# ship: landing #42 (o/r#42) handed off while waiting on its merge queue entry"
        ),
        "{n}"
    );
    assert!(n.contains("\n    agent-land 42 --item ship\n"), "{n}");
}

#[test]
fn a_queue_handoff_agent_queue_refuses_is_asked_once_and_the_wait_goes_on_to_the_merge_ar_11411() {
    let w = world("ship", &[(HANDED_OFF, ""), (0, "")]);
    w.s.on(HANDOFF, 2, "", REFUSED);
    assert_eq!(landing(&w.s, false).merge(), Ok(()));
    assert_eq!(w.s.count(HANDOFF), 1);
    let m = merges(&w.s);
    assert_eq!(m.len(), 2, "{m:?}");
    // tried once: the second run waits for the merge with no --handoff
    assert_eq!(flag(&m[1], "--handoff"), None, "{}", m[1]);
}

/// The second run must read the first entry's removal: agent-land passes one --since, taken before the first enqueue,
/// to both, and the second run's verdict is the landing's.
#[test]
fn after_a_refused_queue_handoff_the_second_wait_reads_the_first_enqueues_since_and_fails_on_its_red_ar_11411(
) {
    let w = world("ship", &[(HANDED_OFF, ""), (1, &format!("{RED}\n"))]);
    w.s.on(HANDOFF, 2, "", REFUSED).ok(RECORD, "");
    assert_eq!(
        landing(&w.s, false).merge(),
        Err(Stop::Fail("merge", RED.into()))
    );
    let m = merges(&w.s);
    assert_eq!(m.len(), 2, "{m:?}");
    let since = flag(&m[0], "--since");
    assert!(since.is_some_and(|s| s.parse::<i64>().is_ok()), "{}", m[0]);
    assert_eq!(flag(&m[1], "--since"), since, "{}", m[1]);
}

/// A --partial landing handed off would merge with partial unset (mark_partial), and reap would close the item.
#[test]
fn a_partial_landings_queue_wait_past_handoff_after_waits_on_so_its_merge_records_partial_yes_ar_11411(
) {
    let w = world("ship", &[(0, "")]);
    w.s.ok(PARTIAL, "");
    assert_eq!(landing(&w.s, true).merge(), Ok(()));
    assert_eq!(flag(&merges(&w.s)[0], "--handoff"), None);
    assert_eq!((w.s.count(HANDOFF), w.s.count(PARTIAL)), (0, 1));
    assert!(!w.store.0.join("handoffs").exists());
}

#[test]
fn negative_control_a_hand_sessions_queue_wait_past_handoff_after_is_never_handed_off_ar_11411() {
    for session in ["", "other"] {
        let w = world(session, &[(0, "")]);
        assert_eq!(landing(&w.s, false).merge(), Ok(()), "{session}");
        assert_eq!(flag(&merges(&w.s)[0], "--handoff"), None, "{session}");
        assert_eq!(w.s.count(HANDOFF), 0, "{session}");
        assert!(!w.store.0.join("handoffs").exists());
    }
}
