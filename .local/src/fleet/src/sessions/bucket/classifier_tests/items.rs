//! The classifier rows of tests/unit/fleet_sessions/fleet_sessions_items.bats (ar-11843), each test named
//! as its bats case was; a file of their own keeps classifier_tests.rs under the file cap.

use super::*;

#[test]
fn an_item_whose_filed_items_run_elsewhere_is_working_not_stalled_and_still_keeps_its_window() {
    // ar-4015, 2026-11-20: the coordinator hub/unity-core-playground:2 read STALLED "its item
    // nightly-green-ucp-2823 is running here" while two fix sessions it filed carried the work.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1,ucp-2"),
        "WORKING clean, nothing on the branch, no plan file, its item coord is carried by live items: ucp-1,ucp-2"
    );
    // the item is still its own running work: not finished, and the blocker stays for the close chain
    assert!(!finished(
        &r,
        "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1"
    ));
    assert_eq!(
        wb(
            &r,
            "'' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord'"
        ),
        "no plan file and nothing merged; its item coord is running here"
    );
    // a merged PR with no plan, or every phase done or queued: the same
    for line in [
        "idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - - - - - - - 'own:coord' - - - ucp-1",
        "idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - 2/2 - - - - - 'own:coord' - - - ucp-1",
    ] {
        assert_eq!(
            b(&r, line),
            "WORKING PR #7 merged, tree clean, its item coord is carried by live items: ucp-1"
        );
    }
    // no carried items is the old read, and unlanded work still wins
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:coord' - - - -"
        ),
        "STALLED clean, nothing on the branch, no plan file, its item coord is running here"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 3 0 - - - 1 - - - - - - - 'own:coord' - - - ucp-1"
        ),
        "STALLED 3 dirty file(s), no PR"
    );
}

#[test]
fn a_running_item_whose_recorded_pr_is_open_elsewhere_carries_the_session_working_not_stalled() {
    // ar-3580, 2026-11-19: ucp-671's PR #2506 rode agent-37's branch and agent-15's idle session read STALLED.
    // item_open_prs, which finds the carrying PR: own_prs.rs, the test of this name.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:ucp-671' - - - 'o/r#2506'"),
        "WORKING clean, nothing on the branch, no plan file, its item ucp-671 is carried by live items: o/r#2506"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:ucp-671' - - - -"
        ),
        "STALLED clean, nothing on the branch, no plan file, its item ucp-671 is running here"
    );
}

#[test]
fn an_idle_clean_lander_is_not_carried_by_its_own_pr_done_and_its_close_verdict_reads_now() {
    // ar-9777, 2026-12-12..14: each lander agent-land refused on hold forgejo stopped read "carried by
    // live items: <its own PR>" for days. session_carried and item_landers: own_prs.rs, handoffs.rs;
    // a DONE row with no blockers closes now: close.rs keys_keep_their_places_and_a_repo_row_has_no_verdict.
    let r = conf();
    let tail = "own:ar-9624 - - - - - ar-9624";
    let base = format!("idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - {tail}");
    assert_eq!(
        b(&r, &base),
        "DONE clean, nothing on the branch, its lander item ar-9624 ended its turn: reap hands it back to own_parked_pr"
    );
    assert_eq!(wb(&r, &format!("'' {base}")), "");
    assert!(finished(&r, &base));
    // its one-shot plan's open phase is the landing the item carries: still DONE
    let phase = format!("idle 0 0 0 30 1 0 0 - - - 1 0/1 'land it' - - - - - {tail}");
    has(
        b(&r, &phase),
        "DONE clean, nothing on the branch, its lander item ar-9624",
    );
    assert_eq!(wb(&r, &format!("'' {phase}")), "");
}

#[test]
fn an_idle_clean_lander_is_still_held_by_dirt_a_branch_ahead_another_item_or_its_landing() {
    let r = conf();
    let tail = "own:ar-9624 - - - - - ar-9624";
    // negative controls: a dirty tree, a branch ahead, a non-lander item beside it, and idle under the threshold
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - {tail}")
        ),
        "STALLED 2 dirty file(s), no PR"
    );
    assert_eq!(
        wb(&r, &format!("'' idle 0 0 0 30 1 0 3 - - - 1 - - - - - - - {tail}")),
        "3 file(s) not on the default branch, no PR; no plan file and nothing merged; its item ar-9624 is running here"
    );
    let two = "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - own:ar-9624,ar-1 - - - - - ar-9624";
    assert_eq!(
        b(&r, two),
        "STALLED clean, nothing on the branch, no plan file, its item ar-1 is running here"
    );
    assert_eq!(
        wb(&r, &format!("'' {two}")),
        "no plan file and nothing merged; its item ar-1 is running here"
    );
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 5 1 0 0 - - - 1 - - - - - - - {tail}")
        ),
        "WORKING idle 5m"
    );
    // its agent-land still running, in a background shell or detached, is the lander landing: WORKING, never DONE
    has(
        b(
            &r,
            "shell 0 0 0 30 1 0 0 - - - 1 - - - - queue - - own:ar-9624 - - - - - ar-9624",
        ),
        "WORKING",
    );
    let detached = "idle 0 0 0 30 1 0 0 - - - 1 - - - - queue - - own:ar-9624 - - - - none ar-9624";
    has(b(&r, detached), "WORKING");
    has(
        wb(&r, &format!("'' {detached}")),
        "its item ar-9624 is running here",
    );
}

#[test]
fn a_queued_slug_close_item_held_by_its_at_time_carries_the_open_item_so_the_session_is_not_stalled(
) {
    // ar-4582: every phase done or queued, a merged PR, and the close item held: WORKING, not the nudged
    // STALLED. carried_by: handoffs.rs, the test of this name.
    assert_eq!(
        b(
            &conf(),
            "idle 0 0 0 30 1 0 0 7 MERGED PASS 1 - 2/2 - - - - - 'own:ar-4554' - - - ar-4554-close"
        ),
        "WORKING PR #7 merged, tree clean, its item ar-4554 is carried by live items: ar-4554-close"
    );
}

#[test]
fn a_merged_side_pr_is_not_done_while_an_item_still_runs_here_every_running_item_names_the_session()
{
    // 2026-11-06: unity-core-playground-agent-6 merged #1922 for steam-untested-reason, read DONE and
    // was told to wind down while its own steam-beta-cut-1106 was running.
    let r = conf();
    let why = "its item steam-beta-cut-1106 is running here";
    let merged = "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'own:steam-beta-cut-1106'";
    assert_eq!(
        b(&r, merged),
        format!("STALLED PR #1922 merged, tree clean, {why}")
    );
    assert!(!finished(&r, merged));
    assert_eq!(wb(&r, &format!("'' {merged}")), why);
    // with every phase ticked the item is the one thing left open, and the reason says so
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - 2/2 - - - - - 'own:steam-beta-cut-1106'"),
        "STALLED PR #1922 merged, tree clean, its item steam-beta-cut-1106 is still open with every phase done or queued"
    );
    // the same with a single-phase plan, or the PR found only in the transcript
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - none - - - - - 'own:steam-beta-cut-1106'"
        ),
        format!("STALLED PR #1922 merged, tree clean, {why}")
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - '#1922' 'own:steam-beta-cut-1106'"
        ),
        format!("STALLED clean, nothing on the branch, its PRs #1922 merged, {why}")
    );
    // a plan with a phase left still names that phase; a removed worktree has nothing left to land
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - 1/2 'P2' - - - - 'own:steam-beta-cut-1106'"
        ),
        "LANDED PR #1922 merged, tree clean, next phase: P2"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 gone 0 0 - - - 1 - - - - - - - 'own:steam-beta-cut-1106'"
        ),
        "DONE its worktree was removed"
    );
}

#[test]
fn a_merged_side_pr_is_done_once_its_item_moves_on_and_every_running_item_names_the_session() {
    let r = conf();
    // negative control: once its own item is done too (moved on), the merge is DONE
    let moved = "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'moved:steam-beta-cut-1106 moved on (done)'";
    assert_eq!(
        b(&r, moved),
        "DONE PR #1922 merged, tree clean, no plan file, its PR landed"
    );
    assert!(finished(&r, moved));
    // two running here: the row names the first, the blockers name each, so `agent-queue move <slug>` gets a real slug
    let two = "idle 0 0 0 30 1 0 0 1922 MERGED PASS 1 - - - - - - - 'own:a,b'";
    assert_eq!(
        b(&r, two),
        "STALLED PR #1922 merged, tree clean, its item a is running here"
    );
    assert_eq!(
        wb(&r, &format!("'' {two}")),
        "its item a is running here; its item b is running here"
    );
}

#[test]
fn an_item_parked_in_review_owns_its_open_pr_the_session_is_done_and_finished_a_running_one_still_blocks(
) {
    // 2026-11-11: sessions that parked their item read "PR open" as unfinished, so wind-down refused
    // and fleet-dispatch's reap never ran.
    let r = conf();
    let rv = "'review:ucp-355 pr 9'";
    for ci in ["FAIL", "PENDING", "PASS"] {
        let line = format!("idle 0 0 0 30 1 0 2 9 OPEN {ci} 1 - - - - - - - {rv}");
        assert_eq!(
            b(&r, &line),
            "DONE PR #9 parked for review, its item ucp-355 owns it"
        );
        assert!(finished(&r, &line));
        assert_eq!(wb(&r, &format!("'' {line}")), "");
    }
    // a plan still decides: a phase left is LANDED and named, a ticked or queued one is DONE
    let left = format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - 1/3 'Phase 2' - - - - {rv}");
    assert_eq!(
        b(&r, &left),
        "LANDED PR #9 parked for review, its item ucp-355 owns it, next phase: Phase 2"
    );
    assert_eq!(wb(&r, &format!("'' {left}")), "next phase: Phase 2");
    assert!(finished(
        &r,
        &format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - 3/3 - - - - - {rv}")
    ));
    assert!(finished(
        &r,
        &format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - none - - - - - {rv}")
    ));
}

#[test]
fn an_item_parked_in_review_owns_only_its_own_clean_pr_a_running_one_still_blocks() {
    let r = conf();
    let rv = "'review:ucp-355 pr 9'";
    // negative controls: a running item, no item, another PR than the item's, dirt, or HEAD outside the PR
    let running = "idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'own:ucp-355'";
    assert_eq!(b(&r, running), "STALLED PR #9 CI red");
    assert_eq!(
        wb(&r, &format!("'' {running}")),
        "PR #9 open, CI FAIL; no plan file and nothing merged; its item ucp-355 is running here"
    );
    assert!(!finished(
        &r,
        "idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - -"
    ));
    for other in ["'review:ucp-355 pr 5'", "'review:ucp-355 pr -'"] {
        assert_eq!(
            b(
                &r,
                &format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - {other}")
            ),
            "STALLED PR #9 CI red"
        );
    }
    assert!(!finished(
        &r,
        &format!("idle 0 0 0 30 1 3 2 9 OPEN FAIL 1 - - - - - - - {rv}")
    ));
    assert!(!finished(
        &r,
        &format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 0 - - - - - - - {rv}")
    ));
    // parked with no PR open is not handed off: files off the branch are still its own
    assert_eq!(
        wb(
            &r,
            &format!("'' idle 0 0 0 30 1 0 2 - - - 1 - - - - - - - {rv}")
        ),
        "2 file(s) not on the default branch, no PR; no plan file and nothing merged"
    );
}

#[test]
fn an_item_parked_in_review_still_blocks_behind_a_live_waiter_or_an_open_ask() {
    let r = conf();
    let rv = "'review:ucp-355 pr 9'";
    // a live waiter (gate or queue) keeps the open PR from being handed off: unfinished and blocked (ar-3923)
    for job in ["gate", "queue"] {
        let line = format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - {job} - - {rv}");
        assert_eq!(b(&r, &line), "STALLED PR #9 CI red");
        assert!(!finished(&r, &line));
        assert_eq!(
            wb(&r, &format!("'' {line}")),
            "PR #9 open, CI FAIL; no plan file and nothing merged"
        );
    }
    // an open ask still decides first
    assert_eq!(
        b(
            &r,
            &format!("idle 0 1 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - {rv}")
        ),
        "NEEDS 1 pending ask(s)"
    );
}

#[test]
fn an_open_pr_another_open_item_names_in_its_pr_is_handed_to_it_done_naming_the_item_close_self_now(
) {
    // ar-5184, 2026-11-24: agent-60 handed red #3320 to the re-gate item ucp-3413 and read STALLED CI red.
    // pr_owner: handed.rs, the test of this name; the close verdict: close.rs an_open_pr_handed_on_closes_self_now.
    let r = conf();
    let h = "'handed:ucp-3413 pr 9'";
    let line = format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - {h}");
    assert_eq!(
        b(&r, &line),
        "DONE PR #9 handed to item ucp-3413, which owns it"
    );
    assert!(finished(&r, &line));
    assert_eq!(wb(&r, &format!("'' {line}")), "");
    // negative controls: dirt, HEAD past the PR, a live gate or queue job, or the item naming another PR
    for l in [
        format!("idle 0 0 0 30 1 3 2 9 OPEN FAIL 1 - - - - - - - {h}"),
        format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 0 - - - - - - - {h}"),
        format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - gate - - {h}"),
        format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - queue - - {h}"),
        "idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'handed:ucp-3413 pr 5'".into(),
    ] {
        assert_eq!(b(&r, &l), "STALLED PR #9 CI red", "{l}");
    }
    assert!(!finished(
        &r,
        "idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - 'handed:ucp-3413 pr 5'"
    ));
}

#[test]
fn an_open_pr_its_items_queued_land_step_names_is_handed_to_that_step_close_self_now() {
    // ar-9523, 2026-12-13: agent-33 filed a land step for #5733 behind hold:forgejo and sat keep "land it".
    // handed_item: handed.rs an_open_pr_its_items_queued_land_step_names_is_handed_to_that_step.
    let r = conf();
    let line = "idle 0 0 0 30 1 0 0 9 OPEN PASS 1 - - - - none - - 'handed:land-a pr 9'";
    assert_eq!(
        b(&r, line),
        "DONE PR #9 handed to item land-a, which owns it"
    );
    assert!(finished(&r, line));
    assert_eq!(wb(&r, &format!("'' {line}")), "");
}

#[test]
fn an_open_pr_its_returned_items_gated_board_row_names_was_handed_back_to_that_row_done_naming_it_close_self_now(
) {
    // ar-8167, 2026-12-03: agent-20 handed unity-core#1271 back to row db-527 behind at/2026-12-04/0600 and
    // read keep forever. gated_row_owner: handed.rs, the test of this name.
    let r = conf();
    let h = "'handed:row:db-527 pr 9'";
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 30 1 0 2 9 OPEN FAIL 1 - - - - - - - {h}")
        ),
        "DONE PR #9 handed back to board row db-527, which owns it"
    );
    let pass = format!("idle 0 0 0 30 1 0 2 9 OPEN PASS 1 - - - - - - - {h}");
    assert!(finished(&r, &pass));
    assert_eq!(wb(&r, &format!("'' {pass}")), "");
}

/// The canary brief a running canary item's dirty tree reads.
fn step(slug: &str) -> String {
    format!("canary {slug} still open: fleet-bench canary score unless one is recorded (a run that recorded none is not the one score), then fleet-dispatch canary-close {slug}; a canary opens no PR")
}

#[test]
fn a_running_canary_with_a_dirty_tree_names_its_score_and_close_never_a_pr() {
    // ar-5878, 2026-11-30: lab agent-9 and razer agent-8 read "dirty file(s), no PR", took the shepherd's
    // open-the-PR nudge as against their canary brief, and sat STALLED 9h.
    let r = conf();
    let s = step("canary-x-2026w49");
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'own:canary-x-2026w49'"
        ),
        format!("STALLED 2 dirty file(s), {s}")
    );
    assert_eq!(
        wb(&r, "'' idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'own:canary-x-2026w49'"),
        format!("2 dirty file(s), {s}; no plan file and nothing merged; its item canary-x-2026w49 is running here")
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 3 - - - 1 - - - - - - - 'own:canary-x-2026w49'"
        ),
        format!("STALLED 3 file(s) not on the default branch, {s}")
    );
    // a worker's run reads moved: while its item runs under the hub's name
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - 'moved:canary-x-2026w49 moved on (running in lab:dotfiles-agent-8)'"),
        format!("STALLED 2 dirty file(s), {s}")
    );
}

#[test]
fn a_running_canary_with_a_dirty_tree_names_its_score_and_close_never_a_pr_on_every_lane() {
    let r = conf();
    // every lane's canary runs that brief: a claude lane with a model, a harness lane, and one beside a side item
    for (it, slug) in [
        ("own:canary-x-2026w50-haiku-ma", "canary-x-2026w50-haiku-ma"),
        ("own:canary-x-2026w50-codex", "canary-x-2026w50-codex"),
        (
            "own:ar-2,canary-x-2026w50-sonnet-me",
            "canary-x-2026w50-sonnet-me",
        ),
    ] {
        assert_eq!(
            b(
                &r,
                &format!("idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - '{it}'")
            ),
            format!("STALLED 2 dirty file(s), {}", step(slug))
        );
    }
    // negative controls: a closed canary, an item that only starts with canary-, one with no week, any other item
    for it in [
        "moved:canary-x-2026w49 moved on (done)",
        "own:canary-score-fix",
        "own:canary-x-w49-haiku",
        "own:ar-1",
    ] {
        assert_eq!(
            b(
                &r,
                &format!("idle 0 0 0 30 1 2 0 - - - 1 - - - - - - - '{it}'")
            ),
            "STALLED 2 dirty file(s), no PR"
        );
    }
}
