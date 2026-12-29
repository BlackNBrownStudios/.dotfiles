//! A Forgejo head's catch-up with its base: the pre-check that waits on the head's own statuses, the merge-up before or
//! after the checks, the green head landed behind a move that cannot touch it, and the exit for one that keeps touching
//! it. Forgejo has no merge queue and no landing turns, so each base read is one fetch and one rev-list count. These
//! were agent_land_forgejo.bats cases.

use super::super::tests::{scripted, FJ_CHECKS as READ, HEAD};
use super::super::{Gate, Land, Stop, EX_CONFLICT};
use super::Up;
use crate::test_util::calls::Script;

const GREEN: &str =
    r#"[{"state":"SUCCESS","name":"checks / test","context":"checks / test","detailsUrl":""}]"#;
const PENDING_RED: &str = r#"[{"state":"FAILURE","name":"checks / lint","context":"checks / lint","detailsUrl":""},{"state":"PENDING","name":"checks / test","context":"checks / test","detailsUrl":""}]"#;
/// How far HEAD is behind the base, read once per catch-up after the fetch.
const BEHIND: &str = "git rev-list --count HEAD..origin/main";
/// The pre-check's "is the head behind" read: rc 0 is current, 1 behind.
const AHEAD: &str = "git merge-base --is-ancestor origin/main HEAD";
const TRIAL: &str = "git -C . merge-tree --write-tree HEAD origin/main";
const MERGE: &str = "git merge -q";
const ABORT: &str = "git merge --abort";
const PUSH: &str = "git push -q origin HEAD:refs/heads/pr-42";
const OWN: &str = "git diff --name-only --no-renames mb HEAD";
const MOVED: &str = "git diff --name-only --no-renames HEAD...origin/main";
const OWN_HUNKS: &str = "git diff -U0 --no-renames mb HEAD --";
const BASE_HUNKS: &str = "git diff -U0 --no-renames mb origin/main --";
/// A non-strict base, as a Forgejo rule without block_on_outdated_branch or a branch read reads.
const LOOSE: &str = "strict no";
/// The board record of a landing that stops short of its merge.
const FAILED: &str = "notes ingest record --stage land --action land-failed";
/// agent-land's own file, which a hot-file case changes on both sides with no readable hunk (so near).
const OWN_FILE: &str = ".local/bin/agent-land";

/// A Forgejo landing of PR 42 on POLICY whose git and forge-pr calls answer from S: HEAD is clean against the base
/// unless a case scripts otherwise, and each read of how far it is behind answers the next of BEHIND_SEQ, the last
/// repeating. Rules a case adds after this lose to these, so a case scripts its own answers first.
fn forgejo(s: &Script, policy: &str, behind_seq: &[u64]) -> Land {
    for n in behind_seq {
        s.ok(BEHIND, &n.to_string());
    }
    s.ok("forge-pr fetch", "").ok(AHEAD, "").ok(TRIAL, "tree");
    s.ok("git merge-base HEAD origin/main", "mb");
    s.on("git rev-parse -q --verify HEAD^2", 1, "", "");
    // no submodules to follow after a merge-up
    s.on("git rev-parse --show-toplevel", 1, "", "");
    s.ok(MERGE, "").ok("git push", "");
    s.ok("headRefOid,mergeable", &format!("{HEAD} MERGEABLE"));
    s.ok(READ, GREEN);
    let mut l = scripted(s, policy);
    l.c.fj = "forgejo.example/o/r".into();
    l.c.head_ref = "pr-42".into();
    l.k.poll = 0;
    l
}

/// The landing's catch-up as gates and checked run it on a base with no merge queue: the pre-check's merge-up when the
/// head's own checks are not live, then [`Land::checks_caught_up`].
fn land(l: &mut Land) -> Gate {
    if !l.head_checks_live() {
        l.catch_up(Up::Before)?;
    }
    l.checks_caught_up()
}

/// A head behind a move that shares FILES with it on both sides, with these `-U0` hunks of each side.
fn shares(s: &Script, files: &str, own: &str, base: &str) {
    s.ok(OWN, files).ok(MOVED, files);
    s.ok(OWN_HUNKS, own).ok(BASE_HUNKS, base);
}

/// ar-10899: home-config's clone has only a `forgejo` remote, and the merge-up went to `origin`, which named no repo.
#[test]
fn a_merge_up_fetches_and_pushes_the_remote_the_pr_is_on() {
    let s = Script::new();
    s.ok("git push -q forgejo HEAD:refs/heads/pr-42", "");
    s.ok("git rev-list --count HEAD..forgejo/main", "1");
    s.ok("git rev-list --count HEAD..forgejo/main", "0");
    s.ok("--is-ancestor forgejo/main HEAD", "");
    let mut l = forgejo(&s, LOOSE, &[]);
    l.c.remote = "forgejo".into();
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!(s.count("git push -q forgejo HEAD:refs/heads/pr-42"), 1);
    assert_eq!(s.count("forge-pr fetch . 0 forgejo"), 3);
    // NEGATIVE CONTROL: nothing names origin
    assert_eq!(s.count("origin"), 0, "{:?}", s.log());
}

/// ar-10899: the base moved during the checks on files the head does not change, so the green head lands behind it.
#[test]
fn a_base_move_on_other_files_during_the_checks_lands_the_green_head_behind_it() {
    let s = Script::new();
    s.ok(OWN, "a.rs").ok(MOVED, "b.rs");
    let mut l = forgejo(&s, LOOSE, &[0, 1]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(PUSH), s.count(MERGE)), (0, 0));
    assert_eq!(s.count(READ), 1);
}

/// ar-10899: a head behind with its own statuses green waits on them, not a merge-up, then lands behind the move.
#[test]
fn a_head_behind_whose_own_statuses_are_green_waits_on_them_then_lands_behind() {
    let s = Script::new();
    s.on(AHEAD, 1, "", "");
    s.ok(OWN, "a.rs").ok(MOVED, "b.rs");
    let mut l = forgejo(&s, LOOSE, &[61]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(PUSH), s.count(MERGE)), (0, 0));
    // the pre-check's read and the wait's
    assert_eq!(s.count(READ), 2);
}

/// ar-10899: a head behind whose own statuses hold a red is merged up before the checks, not waited on.
#[test]
fn a_head_behind_with_a_red_status_is_merged_up_before_the_checks() {
    let s = Script::new();
    s.on(AHEAD, 1, "", "");
    s.on(READ, 0, PENDING_RED, "").ok(READ, GREEN);
    let mut l = forgejo(&s, LOOSE, &[1, 0]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH)), (1, 1));
    // the merge-up came before the wait's one read
    let log = s.log();
    let at = |n: &str| log.iter().position(|l| l.contains(n)).unwrap();
    assert!(at(PUSH) < log.iter().rposition(|l| l.contains(READ)).unwrap());
    assert_eq!(s.count(READ), 2);
}

/// ar-10899: a strict base (a rule that blocks an outdated branch) refuses a head behind it, so the pre-check reads no
/// status and the head is merged up before its one checks wait.
#[test]
fn a_head_behind_a_strict_base_is_merged_up_before_the_checks_without_a_status_read() {
    let s = Script::new();
    s.on(AHEAD, 1, "", "");
    let mut l = forgejo(&s, "strict yes", &[1, 0]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH)), (1, 1));
    assert_eq!(s.count(READ), 1);
}

/// ar-10899: a merge-up that conflicts stops with exit 3 and pushes nothing.
#[test]
fn a_merge_up_that_conflicts_exits_3_with_nothing_pushed() {
    let s = Script::new();
    s.on(AHEAD, 1, "", "").on(TRIAL, 1, "", "");
    s.on(MERGE, 1, "", "CONFLICT (content)").ok(ABORT, "");
    s.ok(FAILED, "");
    let mut l = forgejo(&s, LOOSE, &[2]);
    assert_eq!(land(&mut l), Err(Stop::Exit(EX_CONFLICT)));
    assert_eq!(
        s.count(&format!("{FAILED} --from - --item  --pr  --why conflict: ")),
        1
    );
    assert_eq!((s.count(MERGE), s.count(ABORT)), (1, 1));
    assert_eq!((s.count("git push"), s.count(READ)), (0, 0));
}

/// ar-11169: the base and the head share docs/runbooks/fleet-worker.md, but the base's line 213 is far from the head's
/// lines 9, 58 and 62-63, so the green head lands behind it.
#[test]
fn a_shared_file_whose_hunks_lie_far_apart_lands_the_green_head_behind() {
    let s = Script::new();
    shares(
        &s,
        "docs/runbooks/fleet-worker.md",
        "@@ -9 +9 @@\n@@ -58 +58 @@\n@@ -62,2 +62,2 @@\n",
        "@@ -213,0 +214 @@\n+x\n",
    );
    let mut l = forgejo(&s, LOOSE, &[0, 1]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(PUSH), s.count(MERGE)), (0, 0));
    // NEGATIVE CONTROL: the base's hunk within HUNK_NEAR of the head's line 58 merges it up
    let s = Script::new();
    let near = "@@ -9 +9 @@\n@@ -58 +58 @@\n";
    shares(
        &s,
        "docs/runbooks/fleet-worker.md",
        near,
        "@@ -61,0 +62 @@\n+x\n",
    );
    let mut l = forgejo(&s, LOOSE, &[1]);
    assert_eq!(l.catch_up(Up::After(0)), Ok(true));
    assert_eq!(s.count(PUSH), 1);
}

/// ar-11169: a base that keeps moving near the head's own lines is merged up after each run until it reads current.
#[test]
fn a_base_moving_near_the_heads_lines_is_merged_up_after_each_run_until_current() {
    let s = Script::new();
    shares(&s, OWN_FILE, "", "");
    let mut l = forgejo(&s, LOOSE, &[0, 1, 3, 0]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH)), (2, 2));
    assert_eq!(s.count(READ), 3);
    // the marked merge-up carries the landing trailer
    assert_eq!(s.count(super::TRAILER), 2);
}

/// ar-11169: past three runs on a base still moving near the head's own lines, the landing asks for a person's merge.
#[test]
fn a_base_still_moving_near_the_heads_lines_after_3_runs_exits_3_naming_the_file() {
    let s = Script::new();
    shares(&s, OWN_FILE, "", "");
    s.ok(FAILED, "");
    let mut l = forgejo(&s, LOOSE, &[0, 1]);
    assert_eq!(land(&mut l), Err(Stop::Exit(EX_CONFLICT)));
    assert_eq!(s.count("(.local/bin/agent-land) -- #42"), 1);
    assert_eq!((s.count(PUSH), s.count(READ)), (3, 4));
    // NEGATIVE CONTROL: one run fewer still merges up
    let s = Script::new();
    shares(&s, OWN_FILE, "", "");
    let mut l = forgejo(&s, LOOSE, &[1]);
    l.wait_checks().unwrap();
    assert_eq!(l.catch_up(Up::After(2)), Ok(true));
}

/// ar-10593: a base whose rules and branch could not be read is strict, so a move during the checks is merged up and
/// re-checked, never landed behind.
#[test]
fn an_unread_policy_merges_a_move_during_the_checks_up_and_rechecks() {
    let s = Script::new();
    let mut l = forgejo(&s, "", &[0, 1, 0]);
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH)), (1, 1));
    assert_eq!(s.count(READ), 2);
    // NEGATIVE CONTROL: strict reads no diff to land behind
    assert_eq!(s.count(MOVED), 0);
}
