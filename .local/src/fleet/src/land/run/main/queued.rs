//! A landing on a base with a merge queue, its store ops and programs scripted: the pr-merge flags, a queue verdict's
//! exit and re-land, the disarm and dequeue a stopped run leaves, and the base moving under a queued head. These were
//! agent_land_merge_queue.bats cases; the ops themselves are tested in `land::queue`.

use super::super::base::catchup::{BEHIND, FETCH};
use super::super::tests::{scripted, PR_MERGE};
use super::super::Land;
use crate::land::gate::Stop;
use crate::land::queue::waits::HEAD;
use crate::test_util::calls::Script;

const DEQUEUE: &str = "agent-land-store pr-dequeue";
const DISARM: &str = "agent-land-store pr-disarm";
const RECORD: &str = "ingest record --stage land --action land-failed";
const MERGE_TREE: &str = "git -C . merge-tree --write-tree HEAD origin/main";
const QUEUE: &str = "queue yes";

/// A landing of o/r#42 at HEAD on a base whose policy is POLICY, its programs answered by S.
fn landing(s: &Script, policy: &str) -> Land {
    let mut l = scripted(s, policy);
    l.c.pr_ref = "o/r#42".into();
    l.c.head = HEAD.into();
    l
}

/// The pr-merge op's line for a landing on POLICY, ADMIN or not.
fn merge_line(policy: &str, admin: bool) -> String {
    let s = Script::new();
    s.ok(PR_MERGE, "");
    let mut l = landing(&s, policy);
    l.admin = admin;
    assert_eq!(l.merge_op("1797292920", None).rc, 0);
    let log = s.log();
    assert_eq!(log.len(), 1);
    log[0].clone()
}

#[test]
fn a_queue_base_enqueues_through_the_queue_and_admin_or_no_rule_merges_directly() {
    let line = merge_line(QUEUE, false);
    assert!(
        line.contains(" --queue ") && line.ends_with(&format!("-- {HEAD}")),
        "{line}"
    );
    assert!(line.contains("--since 1797292920") && !line.contains("--admin"));
    let line = merge_line(QUEUE, true);
    assert!(
        line.contains(" --admin ") && !line.contains("--queue"),
        "{line}"
    );
    let line = merge_line("", false);
    assert!(
        !line.contains("--queue") && !line.contains("--admin"),
        "{line}"
    );
}

/// ar-10351, ar-10224: the queue's conflict verdict (pr-merge exit 3) exits 3 as queue_conflict does, never an exit 1.
#[test]
fn a_queue_conflict_verdict_exits_3_and_records_the_conflict() {
    let s = Script::new();
    let why = "#42 never entered main's merge queue: its head conflicts with main (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR; merge origin/main in, resolve, push, then re-run agent-land";
    s.on(PR_MERGE, 3, "", &format!("{why}\n")).ok(RECORD, "");
    s.ok(FETCH, "")
        .ok(MERGE_TREE, "4b825dc642cb6eb9a060e54bf8d69288fbee4904\n");
    assert_eq!(landing(&s, QUEUE).merge(), Err(Stop::Exit(3)));
    assert_eq!(s.count(&format!("--why conflict: {why}")), 1);
}

/// ar-12804: a removal by hand (pr-merge exit 7) exits 7, never the 1 of a queue timeout, so a retry loop does not enqueue
/// the PR again against the hold; it fails no relanding.
#[test]
fn a_removal_by_hand_exits_7_and_a_queue_timeout_stays_exit_1() {
    let s = Script::new();
    let why = "#42 was removed from main's merge queue by hand (manual, by kb; run 9 still queued): no red to fix; re-run agent-land once main's queue should take it again";
    s.on(PR_MERGE, 7, "", &format!("{why}\n")).ok(RECORD, "");
    assert_eq!(landing(&s, QUEUE).merge(), Err(Stop::Exit(7)));
    assert_eq!(s.count(&format!("--why hand-removed: {why}")), 1);
    let s = Script::new();
    s.on(
        PR_MERGE,
        1,
        "",
        "#42 is still in main's merge queue after 3600s: re-run agent-land to wait again\n",
    )
    .ok(RECORD, "");
    assert!(matches!(
        landing(&s, QUEUE).merge(),
        Err(Stop::Fail("merge", _))
    ));
}

/// ar-12396: a queue conflict verdict names the paths the head conflicts in with the fetched base, so conflicts can
/// be counted by file; a fetch that fails records the verdict alone.
#[test]
fn a_queue_conflict_verdict_records_the_paths_the_head_conflicts_in_with_the_base() {
    let why = "#42 left main's merge queue unmerged (merge_conflict): its head conflicts with main or an entry ahead of it in the queue";
    let s = Script::new();
    s.on(PR_MERGE, 3, "", &format!("{why}\n"))
        .ok(RECORD, "")
        .ok(FETCH, "");
    s.on(MERGE_TREE, 1, CONFLICTED_TREE, "");
    assert_eq!(landing(&s, QUEUE).merge(), Err(Stop::Exit(3)));
    assert_eq!(
        s.count(&format!(
            "--why conflict: {why}; with origin/main it conflicts in docs/a.md, src/lib.rs"
        )),
        1
    );
    let s = Script::new();
    s.on(PR_MERGE, 3, "", &format!("{why}\n")).ok(RECORD, "");
    s.on(FETCH, 1, "", "network down");
    assert_eq!(landing(&s, QUEUE).merge(), Err(Stop::Exit(3)));
    assert_eq!(s.count(&format!("--why conflict: {why} --")), 1);
    assert_eq!(s.count(MERGE_TREE), 0);
}

/// A merge-tree answer for a head that conflicts in two files, one of them at three stages.
const CONFLICTED_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904\n100644 1111111111111111111111111111111111111111 1\tdocs/a.md\n100644 2222222222222222222222222222222222222222 2\tdocs/a.md\n100644 3333333333333333333333333333333333333333 3\tdocs/a.md\n100644 4444444444444444444444444444444444444444 2\tsrc/lib.rs\n\nAuto-merging docs/a.md\nCONFLICT (content): Merge conflict in docs/a.md\n";

const RED: &str = "#42 left main's merge queue unmerged (failed status checks; run 9, failed: fast (unit, 3)): fix the red on the PR (fix-ci), push, then re-run";
const SHOW: &str = "agent-queue show crit --json";
const ADD: &str = "agent-queue add --project dotfiles --priority high --from auto:validate --slug land-crit-01234567";

/// A validate pass of crit's PR whose author item reads AUTHOR, the queue wait answering RC with WHY.
fn validated(s: &Script, author: &str, rc: i32, why: &str) -> Result<(), Stop> {
    s.on(PR_MERGE, rc, "", &format!("{why}\n"));
    s.ok(SHOW, author);
    let mut l = landing(s, QUEUE);
    (l.c.verdict, l.c.item) = ("pass".into(), "crit".into());
    l.merge()
}

const HELD_ON_ASK: &str = r#"{"state":"queued","hold":"ask:a-1","project":"dotfiles"}"#;

/// ar-10109, ar-10131: #5930 idled 24h, its author item held on an unrelated ask and nobody re-landing the PR.
#[test]
fn a_validate_pass_that_goes_red_in_the_queue_with_its_author_held_on_an_ask_queues_a_re_land_item()
{
    let s = Script::new();
    s.ok(ADD, "");
    let end = validated(&s, HELD_ON_ASK, 1, RED);
    assert_eq!(end, Err(Stop::Fail("merge", RED.into())));
    assert_eq!(s.count(ADD), 1);
}

#[test]
fn a_queue_run_that_ends_with_the_pr_still_open_goes_through_the_same_re_land_once() {
    let s = Script::new();
    s.on(
        ADD,
        1,
        "",
        "agent-queue: land-crit-01234567 is already in the queue\n",
    );
    s.ok("agent-land-store pr-view", "OPEN");
    let end = validated(&s, HELD_ON_ASK, 0, "");
    assert_eq!(
        end,
        Err(Stop::Fail("merge", "#42 reads OPEN, not MERGED".into()))
    );
    assert_eq!(s.count(ADD), 1);
}

#[test]
fn negative_control_an_author_in_review_or_a_pr_closed_in_the_queue_queues_no_re_land() {
    let s = Script::new();
    let review = r#"{"state":"review","project":"dotfiles"}"#;
    assert!(validated(&s, review, 1, RED).is_err());
    assert_eq!(s.count("agent-queue add"), 0);
    let s = Script::new();
    let closed = "#42 was closed while in main's merge queue: reopen it and re-run agent-land, or drop the item";
    assert!(validated(&s, HELD_ON_ASK, 1, closed).is_err());
    assert_eq!(s.count("agent-queue"), 0);
}

/// A landing that armed its PR's auto-merge (`own`), on POLICY.
fn armed(s: &Script, policy: &str) -> Land {
    let mut l = landing(s, policy);
    l.armed = true;
    l
}

/// ar-11115: GitHub keeps auto-merge across a push, so a PR a failed run left armed merged a later push no run gated
/// (#6708).
#[test]
fn a_run_that_ends_unmerged_disarms_on_a_queue_base_or_one_whose_rules_were_unread() {
    for policy in [QUEUE, "queue unread"] {
        let s = Script::new();
        s.ok(DISARM, "");
        armed(&s, policy).disarm();
        assert_eq!(s.count(DISARM), 1, "{policy}");
    }
}

#[test]
fn negative_control_a_landed_run_an_unarmed_one_or_a_base_with_no_queue_disarms_nothing() {
    let s = Script::new();
    let mut landed = armed(&s, QUEUE);
    landed.c.landed = true;
    landed.disarm();
    let mut unarmed = armed(&s, QUEUE);
    unarmed.armed = false;
    unarmed.disarm();
    armed(&s, "").disarm();
    assert!(s.log().is_empty());
}

/// ar-11521 (#6928): an auto-merge armed before the protected-file gate asked was queued by GitHub on the next green
/// head, with the human's ask unanswered.
#[test]
fn the_protected_gate_takes_the_pr_out_of_the_queue_then_off_auto_merge_even_when_the_dequeue_fails(
) {
    for dequeue_rc in [0, 1] {
        let s = Script::new();
        s.on(DEQUEUE, dequeue_rc, "", "").ok(DISARM, "");
        landing(&s, QUEUE).unarm();
        let log = s.log();
        assert_eq!(log.len(), 2);
        assert!(log[0].starts_with(DEQUEUE) && log[1].starts_with(DISARM));
    }
    let s = Script::new();
    landing(&s, "").unarm();
    assert!(s.log().is_empty());
}

/// The base reads BEHIND commits ahead of the head, and merge-tree answers RC.
fn moved(s: &Script, behind: &str, rc: i32) {
    s.ok(FETCH, "").ok(BEHIND, behind);
    s.on(
        MERGE_TREE,
        rc,
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904\n",
        "",
    );
}

/// toasty-spindle P5: the queue's merge_group run tests the head merged with the base, so nothing is merged up.
#[test]
fn a_queued_head_behind_its_base_with_no_conflict_is_neither_dequeued_nor_merged_up() {
    let s = Script::new();
    moved(&s, "0", 0);
    assert_eq!(landing(&s, QUEUE).queue_conflict(), Ok(()));
    assert_eq!(s.count(MERGE_TREE), 0);
    let s = Script::new();
    moved(&s, "2", 0);
    assert_eq!(landing(&s, QUEUE).queue_conflict(), Ok(()));
    assert_eq!(s.count(MERGE_TREE), 1);
    assert_eq!(
        s.count(DEQUEUE) + s.count("git merge ") + s.count("git push"),
        0
    );
}

/// GH006, ar-9376: GitHub refuses the lander's push of the resolution to a queued head, so a conflict dequeues first.
#[test]
fn a_head_that_conflicts_with_its_moved_base_leaves_the_queue_and_exits_3_even_when_the_dequeue_fails(
) {
    for dequeue_rc in [0, 1] {
        let s = Script::new();
        moved(&s, "1", 1);
        s.on(DEQUEUE, dequeue_rc, "", "").ok(RECORD, "");
        assert_eq!(landing(&s, QUEUE).queue_conflict(), Err(Stop::Exit(3)));
        assert_eq!(s.count(DEQUEUE), 1);
        assert_eq!(
            s.count("--why conflict: behind origin/main by 1 and merging it conflicts"),
            1
        );
        assert_eq!(s.count(PR_MERGE) + s.count("git push"), 0);
    }
}

/// ar-12396: the pre-check's conflict names the paths merge-tree lists.
#[test]
fn a_head_that_conflicts_with_its_moved_base_records_the_conflicting_paths() {
    let s = Script::new();
    s.ok(FETCH, "")
        .ok(BEHIND, "1")
        .on(MERGE_TREE, 1, CONFLICTED_TREE, "");
    s.ok(DEQUEUE, "").ok(RECORD, "");
    assert_eq!(landing(&s, QUEUE).queue_conflict(), Err(Stop::Exit(3)));
    assert_eq!(
        s.count("--why conflict: behind origin/main by 1 and merging it conflicts in docs/a.md, src/lib.rs --"),
        1
    );
}
