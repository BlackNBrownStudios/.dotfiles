//! The head check over a scripted checkout and forge (`test_util::calls`): a checkout off the PR's head names where to
//! run from, and a fresh push waits for the forge to read it. These were agent_land_head_catchup.bats cases.

use super::super::tests::{scripted, HEAD};
use super::super::Land;
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;

/// The PR's head, which the checkout's HEAD is not.
const PR_HEAD: &str = "aaaaaaaabbbbbbbb";
const LS_REMOTE: &str = "git ls-remote origin refs/heads/pr-42";
const WORKTREES: &str = "git worktree list --porcelain";
const TOPLEVEL: &str = "git rev-parse --show-toplevel";
/// The PR's head as head_caught_up reads it.
const VIEW: &str = "-- headRefOid .headRefOid";

/// A landing of PR 42, whose head is PR_HEAD on branch pr-42, from a checkout at HEAD.
fn off_head(s: &Script) -> Land {
    let mut l = scripted(s, "");
    l.c.head = PR_HEAD.into();
    l.c.head_ref = "pr-42".into();
    l.k.poll = 0;
    l
}

/// The cause of a stop at the head step; it panics on any other end.
fn head_failed(end: Result<(), Stop>) -> String {
    match end {
        Err(Stop::Fail("head", why)) => why,
        other => panic!("not a stop at head: {other:?}"),
    }
}

/// origin's pr-42 is TIP.
fn tip(s: &Script, tip: &str) {
    s.ok(LS_REMOTE, &format!("{tip}\trefs/heads/pr-42"));
}

/// A checkout off the PR's head, with WORKTREES listed and the checkout at /srv/here: where own_head says to run from.
fn said(list: &str) -> String {
    let s = Script::new();
    tip(&s, PR_HEAD);
    s.ok(WORKTREES, list).ok(TOPLEVEL, "/srv/here");
    let why = head_failed(off_head(&s).own_head());
    assert_eq!(s.count(VIEW), 0, "no wait on the PR");
    assert!(
        s.log().iter().all(|l| l.starts_with("git ")),
        "a forge call: {:?}",
        s.log()
    );
    why
}

#[test]
fn a_checkout_that_is_not_the_prs_head_stops_at_head_naming_the_prs_worktree() {
    let list = "worktree /srv/main\nHEAD 0123456789abcdef\nbranch refs/heads/main\n\nworktree /srv/wt/r-pr-42\nHEAD aaaaaaaabbbbbbbb\nbranch refs/heads/pr-42\n\nworktree /srv/wt/r-pr-420\nHEAD cccccccc\nbranch refs/heads/pr-420\n";
    let why = said(list);
    assert_eq!(
        why,
        "HEAD 01234567 is not the PR's head aaaaaaaa: run from the PR's checkout: /srv/wt/r-pr-42"
    );
}

#[test]
fn a_worktree_list_longer_than_the_pipe_buffer_after_the_match_still_names_the_prs_worktree_ar_6685(
) {
    let mut list = String::from(
        "worktree /srv/wt/r-pr-42\nHEAD aaaaaaaabbbbbbbb\nbranch refs/heads/pr-42\n\n",
    );
    for i in 1..=4000 {
        list += &format!("worktree /srv/wt/pad-{i}\nHEAD cccccccc\nbranch refs/heads/pad-{i}\n\n");
    }
    assert!(said(&list).ends_with("run from the PR's checkout: /srv/wt/r-pr-42"));
}

#[test]
fn a_head_that_differs_in_the_prs_own_checkout_says_push_or_pull_not_run_from_here() {
    let why = said("worktree /srv/here\nHEAD 0123456789abcdef\nbranch refs/heads/pr-42\n");
    assert!(
        why.contains("though this checkout has pr-42: push your commits, or pull the branch"),
        "{why}"
    );
    assert!(!why.contains("run from the PR's checkout"), "{why}");
}

#[test]
fn a_head_that_differs_with_no_worktree_on_the_prs_branch_says_so_instead_of_naming_a_path() {
    let why = said("worktree /srv/main\nHEAD 0123456789abcdef\nbranch refs/heads/main\n");
    assert!(why.contains("no checkout of pr-42 is listed"), "{why}");
}

#[test]
fn a_head_that_differs_when_ls_remote_fails_gives_the_worktree_diagnosis_with_no_wait() {
    let s = Script::new();
    s.on(LS_REMOTE, 128, "", "fatal: unable to access");
    s.ok(WORKTREES, "").ok(TOPLEVEL, "/srv/here");
    let why = head_failed(off_head(&s).own_head());
    assert!(why.contains("no checkout of pr-42 is listed"), "{why}");
    assert_eq!(s.count(VIEW), 0);
}

#[test]
fn a_head_that_differs_on_a_fork_points_at_gh_pr_checkout_never_at_a_same_named_local_branch() {
    let s = Script::new();
    let mut l = off_head(&s);
    l.c.cross = true;
    l.c.head_ref = "main".into();
    let why = head_failed(l.own_head());
    assert!(why.contains("on a fork: gh pr checkout 42"), "{why}");
    assert_eq!((s.count(LS_REMOTE), s.count(WORKTREES)), (0, 0));
}

#[test]
fn a_fresh_push_the_pr_has_not_read_yet_is_read_again_until_it_reads_head_which_the_landing_then_pins(
) {
    let s = Script::new();
    tip(&s, HEAD);
    s.ok(VIEW, PR_HEAD).ok(VIEW, HEAD);
    let mut l = off_head(&s);
    assert_eq!(l.own_head(), Ok(()));
    assert_eq!(l.c.head, HEAD);
    assert_eq!((s.count(LS_REMOTE), s.count(VIEW)), (1, 2));
}

#[test]
fn a_fresh_push_the_pr_never_reads_within_the_bound_stops_at_head() {
    let s = Script::new();
    tip(&s, HEAD);
    s.ok(VIEW, PR_HEAD);
    let mut l = off_head(&s);
    l.k.tries = 3;
    let why = head_failed(l.own_head());
    assert_eq!(why, "HEAD 01234567 is origin's pr-42, but the PR still reads aaaaaaaa after 3 polls: re-run once GitHub catches up");
    assert_eq!(s.count(VIEW), 3);
}

#[test]
fn a_fresh_push_the_forge_cannot_read_names_the_error_not_an_empty_head() {
    let s = Script::new();
    tip(&s, HEAD);
    s.on(VIEW, 1, "", "gh: API rate limit exceeded (HTTP 403)\n");
    let mut l = off_head(&s);
    l.k.tries = 2;
    let why = head_failed(l.own_head());
    assert!(why.contains("but the PR still reads nothing (gh: gh: API rate limit exceeded (HTTP 403)) after 2 polls"), "{why}");
}

/// `--head` pins the landing to the commit the human approved: an open PR at another head stops at head before any
/// call, the approved one (any case, any prefix of 7 or more) and a merged PR go on (ar-12395).
#[test]
fn an_open_pr_pushed_past_the_approved_head_stops_and_the_approved_one_goes_on() {
    let s = Script::new();
    let mut l = scripted(&s, "");
    l.c.head = PR_HEAD.into();
    l.state = "OPEN".into();
    l.c.approved_head = "0123456789ab".into();
    let why = head_failed(l.approved_head());
    assert_eq!(why, "#42 is at aaaaaaaa now, not 01234567, the commit the human approved (--head): a push after their yes needs a new one, so nothing merged");
    l.state = "MERGED".into();
    assert!(l.approved_head().is_ok(), "a merged PR has nothing to pin");
    l.state = "OPEN".into();
    for pin in ["aaaaaaaabb", "aaaaaaaabbbbbbbb", ""] {
        l.c.approved_head = pin.into();
        assert!(l.approved_head().is_ok(), "{pin}");
    }
    l.c.head = "AAAAAAAABBBBBBBB".into();
    l.c.approved_head = "aaaaaaaabb".into();
    assert!(
        l.approved_head().is_ok(),
        "the forge's case is not the pin's"
    );
}

/// A merge-up this run pushed moves the pin to the head it pushed, in the words a fresh run lands with, so the run's
/// own push is never read as one after the human's yes (code review of ar-12395).
#[test]
fn a_pushed_merge_up_carries_the_pin_to_the_pushed_head() {
    let s = Script::new();
    let mut l = scripted(&s, "");
    l.argv = ["42", "--head", "aaaaaaaabb", "--item", "cap"]
        .map(String::from)
        .to_vec();
    l.c.approved_head = "aaaaaaaabb".into();
    l.carry_pin();
    let pushed = l.here();
    assert_eq!(l.argv[2], pushed);
    assert_eq!(l.c.approved_head, pushed.to_lowercase());
    l.c.head = pushed.clone();
    l.state = "OPEN".into();
    assert!(l.approved_head().is_ok());
    // No pin, nothing carried.
    l.c.approved_head.clear();
    l.argv = ["42"].map(String::from).to_vec();
    l.carry_pin();
    assert!(l.c.approved_head.is_empty() && l.argv == ["42"]);
}

/// The item's merge ask at the pinned head moves with the pin, so a run that stops before it merges leaves dispatch an
/// approved head; one recorded at another head is not this yes and stays (code review of ar-12395).
#[test]
fn a_pushed_merge_up_moves_the_items_merge_ask_at_the_pinned_head_only() {
    for (at, sets) in [("AAAAAAAABB", 1), ("cccccccccc", 0)] {
        let s = Script::new();
        let it = format!(r#"{{"merge_ask":"a1 {at}"}}"#);
        s.ok("agent-queue show cap --json", &it)
            .ok("agent-queue set cap", "");
        let mut l = scripted(&s, "");
        l.c.item = "cap".into();
        l.c.approved_head = "aaaaaaaabb".into();
        l.carry_pin();
        let moved = format!("agent-queue set cap merge_ask=a1 {}", l.here());
        assert_eq!(s.count(&moved), sets, "{at}: {:?}", s.log());
        assert_eq!(s.count("agent-queue set"), sets, "{at}: {:?}", s.log());
    }
}
