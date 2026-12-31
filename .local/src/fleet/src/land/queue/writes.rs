//! The merge queue writes on scripted gh: pr-dequeue, pr-disarm, a failed review's drop (pr-dequeue --failed-by) and the
//! queue_stall stamp. These were agent_land_merge_queue.bats cases.

use super::waits::{answer, HEAD};
use super::*;
use fleet_base::test_util::calls::Script;

/// The entry read (ENTRY_QUERY) a dequeue, a disarm and a drop make.
const ENTRY: &str = "id state isInMergeQueue";
const DEQUEUE_WRITE: &str = "-f id=PR_kw42 -f query=mutation($id: ID!) { dequeuePullRequest";
const DISARM_WRITE: &str =
    "-f id=PR_kw42 -f query=mutation($id: ID!) { disablePullRequestAutoMerge";

const HELD: &str =
    r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":true,"autoMergeRequest":null}"#;
const FREE: &str =
    r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null}"#;
const AUTO: &str = r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-22T23:22:04Z"}}"#;
const QUEUED_ARMED: &str = r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-21T23:20:05Z"}}"#;
const REFUSED: &str = "HTTP 403: Resource not accessible by integration\n";

/// The entry reads PULLS answer in order, the last one repeating.
fn entries(s: &Script, pulls: &[&str]) {
    for p in pulls {
        s.ok(ENTRY, &answer(p));
    }
}

/// OP on #42 of o/r onto main.
fn op(name: &str) -> i32 {
    let a = [
        name, "--pr", "42", "--pr-ref", "o/r#42", "--base", "main", "--",
    ];
    dispatch(&Call::parse(&strs(&a), &[]).unwrap()).unwrap()
}

/// ar-11115: GitHub keeps auto-merge across a push, so a PR a failed run left armed merged a later push no run gated.
#[test]
fn an_armed_pr_out_of_the_queue_is_disarmed() {
    let s = Script::new();
    entries(&s, &[AUTO]);
    s.ok(DISARM_WRITE, "{}");
    assert_eq!(op("pr-disarm"), 0);
    assert_eq!(s.count(DISARM_WRITE), 1);
}

#[test]
fn negative_control_a_queued_or_unarmed_pr_is_never_disarmed() {
    for pull in [QUEUED_ARMED, FREE] {
        let s = Script::new();
        entries(&s, &[pull]);
        assert_eq!(op("pr-disarm"), 0);
        assert_eq!(s.log().len(), 1);
    }
}

#[test]
fn a_refused_disarm_exits_1_unless_a_second_read_finds_the_auto_merge_gone() {
    let s = Script::new();
    entries(&s, &[AUTO]);
    s.on(DISARM_WRITE, 1, "", REFUSED);
    assert_eq!(op("pr-disarm"), 1);
    assert_eq!(s.count(ENTRY), 2);
    let s = Script::new();
    entries(&s, &[AUTO, FREE]);
    s.on(DISARM_WRITE, 1, "", REFUSED);
    assert_eq!(op("pr-disarm"), 0);
}

#[test]
fn a_disarm_whose_read_fails_exits_1_with_no_write() {
    let s = Script::new();
    s.on(ENTRY, 1, "", REFUSED);
    assert_eq!(op("pr-disarm"), 1);
    assert_eq!(s.log().len(), 1);
}

/// GH006, ar-9376: GitHub refuses any push to a queued PR's branch.
#[test]
fn a_queued_pr_is_dequeued_by_its_node_id() {
    let s = Script::new();
    entries(&s, &[HELD]);
    s.ok(DEQUEUE_WRITE, "{}");
    assert_eq!(op("pr-dequeue"), 0);
    assert_eq!(s.count(DEQUEUE_WRITE), 1);
}

#[test]
fn a_dequeue_that_fails_with_the_pr_still_queued_exits_1() {
    let s = Script::new();
    entries(&s, &[HELD]);
    s.on(DEQUEUE_WRITE, 1, "", REFUSED);
    assert_eq!(op("pr-dequeue"), 1);
    assert_eq!(s.count(ENTRY), 2);
}

#[test]
fn negative_control_a_pr_not_queued_or_let_go_since_the_read_is_no_failed_dequeue() {
    let s = Script::new();
    entries(&s, &[r#"{"id":"PR_kw42","isInMergeQueue":false}"#]);
    assert_eq!(op("pr-dequeue"), 0);
    assert_eq!(s.count(DEQUEUE_WRITE), 0);
    let s = Script::new();
    entries(&s, &[HELD, FREE]);
    s.on(
        DEQUEUE_WRITE,
        1,
        "",
        "GraphQL: Pull request is not in the merge queue\n",
    );
    assert_eq!(op("pr-dequeue"), 0);
}

/// A failed review's drop of #42 by validate-crit-01234567, its entry reads answering PULLS, its writes WRITE_RC.
fn drop_of(pulls: &[&str], write_rc: i32) -> (Script, Option<String>) {
    let s = Script::new();
    entries(&s, pulls);
    for w in [DEQUEUE_WRITE, DISARM_WRITE] {
        match write_rc {
            0 => s.ok(w, "{}"),
            rc => s.on(w, rc, "", REFUSED),
        };
    }
    let a = [
        "pr-dequeue",
        "--pr",
        "42",
        "--pr-ref",
        "o/r#42",
        "--base",
        "main",
        "--failed-by",
        "validate-crit-01234567",
        "--poll",
        "30",
        "--",
    ];
    let said = answer_of(&Call::parse(&strs(&a), &[]).unwrap()).unwrap();
    assert_eq!(
        (said.rc, said.err.as_str()),
        (0, ""),
        "a failed-by drop always exits 0"
    );
    (s, said.out)
}

/// #6935 sat at the head of main's queue with review=failure until a hand dequeue (ar-11467).
#[test]
fn a_failed_review_takes_a_queued_pr_out_and_an_armed_one_off_auto_merge() {
    let (s, note) = drop_of(&[HELD, FREE], 0);
    assert_eq!(note, None);
    assert_eq!((s.count(DEQUEUE_WRITE), s.count(DISARM_WRITE)), (1, 0));
    let (s, note) = drop_of(&[AUTO, FREE], 0);
    assert_eq!(note, None);
    assert_eq!((s.count(DEQUEUE_WRITE), s.count(DISARM_WRITE)), (0, 1));
}

#[test]
fn a_failed_review_reads_again_when_is_in_merge_queue_lags_the_enqueue() {
    let (s, note) = drop_of(&[FREE, HELD, FREE], 0);
    assert_eq!(note, None);
    assert_eq!(s.count(DEQUEUE_WRITE), 1);
    assert_eq!(s.sleeps(), ["sleep 30", "sleep 30"]);
}

#[test]
fn a_failed_reviews_dequeue_that_keeps_failing_says_the_pr_can_still_merge_and_the_hand_step() {
    let (s, note) = drop_of(&[HELD], 1);
    let note = note.unwrap();
    assert!(note.starts_with("#42 can still merge, since it may be in main's merge queue or set to auto-merge (dequeuePullRequest(input: {id: $id}): HTTP 403: Resource not accessible by integration)"), "{note}");
    assert!(note.contains("gh pr merge 42 --disable-auto"));
    assert_eq!(s.count(DEQUEUE_WRITE), 5);
}

#[test]
fn a_failed_review_of_a_pr_the_queue_merged_first_says_it_merged_and_needs_a_revert() {
    let merged = r#"{"id":"PR_kw42","state":"MERGED","isInMergeQueue":false}"#;
    let (_s, note) = drop_of(&[HELD, merged], 1);
    assert_eq!(note.as_deref(), Some("#42 MERGED into main before it could leave the merge queue, its review failed: revert it or land the fix"));
}

#[test]
fn negative_control_a_failed_review_of_a_pr_neither_queued_nor_armed_writes_nothing() {
    let (s, note) = drop_of(&[FREE], 0);
    assert_eq!(note, None);
    assert_eq!(s.count("mutation"), 0);
}

/// ar-11415: a timed-out wait's stamp, as `queue-stall-stamp ITEM` with TRIES.
fn stamp(item: &str, tries: u32) -> Result<(), String> {
    let s = Stamp {
        item,
        base: "main",
        busy: 75,
        tries,
    };
    write_stamp(&s, HEAD)
}

#[test]
fn a_stall_stamp_sets_the_items_queue_stall_to_its_head() {
    let s = Script::new();
    s.ok("agent-queue set", "");
    assert_eq!(stamp("ship", 1), Ok(()));
    assert_eq!(
        s.log(),
        [format!("agent-queue set ship queue_stall={HEAD}")]
    );
}

#[test]
fn a_stamp_that_fails_says_why_and_a_busy_store_is_tried_up_to_tries() {
    let s = Script::new();
    s.on("agent-queue set", 1, "", "agent-queue: no item nosuch\n");
    assert_eq!(
        stamp("nosuch", 3),
        Err("agent-queue set exited 1: agent-queue: no item nosuch".into())
    );
    assert_eq!(s.count("agent-queue set"), 1);
    let s = Script::new();
    s.on("agent-queue set", 75, "", "store locked\n");
    assert_eq!(
        stamp("ship", 2),
        Err("agent-queue set exited 75: store locked".into())
    );
    assert_eq!(s.count("agent-queue set"), 2);
}

#[test]
fn negative_control_no_item_stamps_nothing() {
    let s = Script::new();
    stall_stamp(
        &Stamp {
            item: "",
            base: "main",
            busy: 75,
            tries: 1,
        },
        HEAD,
    );
    assert!(s.log().is_empty());
}
