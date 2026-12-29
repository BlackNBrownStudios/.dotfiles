//! The classifier cases tests/unit/fleet_sessions drove through `fleet-sessions store bucket|blockers|finished`,
//! each test named as its bats case was and each row in the case's own shell words, so a row reads
//! as the bats line it replaced (ar-11827).

use super::tests::rule;
use super::*;
use crate::usage::command_words::split;

/// The bats suite's rule: the settings registry's FLEET_IDLE_MIN is 20, the conf's FLEET_SHELL_STALE_MIN 120.
fn conf() -> Rule {
    Rule {
        idle_min: 20,
        stale_min: 120,
        ..rule()
    }
}

fn words(line: &str) -> Vec<String> {
    split(line).unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// `b <facts>`: session_bucket's "<bucket> <reason>".
fn b(r: &Rule, line: &str) -> String {
    session_bucket(&Facts::new(&words(line)), r)
}

/// `work_blockers <ask ids> <facts>`.
fn wb(r: &Rule, line: &str) -> String {
    let w = words(line);
    work_blockers(&w[0], &Facts::new(&w[1..]), r)
}

fn finished(r: &Rule, line: &str) -> bool {
    session_finished(&Facts::new(&words(line)), r)
}

#[track_caller]
fn has(got: String, part: &str) {
    assert!(got.contains(part), "{got:?} lacks {part:?}");
}

#[test]
fn a_finished_plan_waits_20m_idle_before_done() {
    // ar-167: all phases, a removed worktree and a plan-less merge are each DONE only at FLEET_IDLE_MIN.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "WORKING idle 19m"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "DONE PR #875 merged, tree clean, all 3 phases done"
    );
    assert_eq!(b(&r, "idle 0 0 0 19 gone 0 0 - - - 1"), "WORKING idle 19m");
    assert_eq!(
        b(&r, "idle 0 0 0 20 gone 0 0 - - - 1"),
        "DONE its worktree was removed"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - -"),
        "WORKING idle 19m"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - -"),
        "DONE PR #875 merged, tree clean, no plan file, its PR landed"
    );
    // a background shell does not make a finished plan DONE early either
    assert_eq!(
        b(&r, "shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "WORKING shell"
    );
}

#[test]
fn waiting_and_busy_win_over_the_sessions_own_work_facts() {
    let r = conf();
    has(
        b(&r, "waiting 0 2 1 99 1 0 0 875 MERGED PASS 1"),
        "NEEDS waiting",
    );
    assert_eq!(
        b(&r, "busy 0 0 0 99 1 0 0 875 MERGED PASS 1"),
        "WORKING busy"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 99 1 0 0 875 MERGED PASS 1 - 1/2 x"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "busy 0 0 0 99 1 4 0 9 OPEN FAIL 1 - 1/3 x no"),
        "WORKING busy"
    );
}

#[test]
fn an_idle_session_with_a_heavy_child_is_still_working() {
    assert_eq!(
        b(&conf(), "idle 0 0 1 99 1 3 0 - - - 1"),
        "WORKING heavy child process"
    );
}

#[test]
fn idle_under_fleet_idle_min_is_working_at_it_the_facts_decide() {
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 875 MERGED PASS 1"),
        "WORKING idle 19m"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - 1/2 'ship it'"),
        "LANDED PR #875 merged, tree clean, next phase: ship it"
    );
}

#[test]
fn no_pr_dirty_or_ahead_is_stalled_clean_is_chat_a_closed_pr_is_stalled_unless_its_own_merged() {
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 4 0 - - - 1"),
        "STALLED 4 dirty file(s), no PR"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 2 - - - 1"),
        "STALLED 2 file(s) not on the default branch, no PR"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1"),
        "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 7 CLOSED PASS 1"),
        "STALLED PR #7 closed without merging"
    );
    assert_eq!(
        wb(&r, "'' idle 0 0 0 30 1 0 0 7 CLOSED PASS 1"),
        "PR #7 closed without merging; no plan file and nothing merged"
    );
    // closed beside a merged PR of its own: replaced, so the plan decides as for a merge
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - - - - - - '#8'"),
        "DONE PR #7 closed, its PRs #8 merged, no plan file, its PR landed"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - 1/2 'Phase 2' - - - '#8'"
        ),
        "LANDED PR #7 closed, its PRs #8 merged, next phase: Phase 2"
    );
    assert_eq!(
        wb(
            &r,
            "'' idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - - - - - - '#8'"
        ),
        ""
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 0 0 0 - - - 1"),
        "CHAT not in a git repo"
    );
}

#[test]
fn work_blockers_names_every_reason_finished_is_false_and_nothing_when_it_is_true() {
    let r = conf();
    assert_eq!(
        wb(&r, "'' busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 - no"),
        ""
    );
    assert_eq!(
        wb(&r, "'aB12cd,Xy34zw' busy 0 2 0 0 1 3 0 875 MERGED PASS 0 'Tests' 1/3 'Phase 2' no"),
        "open ask aB12cd; open ask Xy34zw; nightly red after PR #875: Tests; 3 dirty file(s); commits after merged PR #875; next phase: Phase 2"
    );
    assert_eq!(
        wb(&r, "'' busy 0 0 0 0 1 0 0 9 OPEN FAIL 1 - - - no"),
        "PR #9 open, CI FAIL; no plan file and nothing merged"
    );
    assert_eq!(
        wb(&r, "'' busy 0 0 0 0 0 0 0 - - - 1 - - -"),
        "not in a git repo"
    );
    // finished and an empty blocker list are one fact: every session_finished vector agrees
    for v in [
        "0 0 875 MERGED PASS 1 - 3/3 -",
        "0 0 875 MERGED PASS 1 - 2/3 x",
        "1 0 875 MERGED PASS 1 - 3/3 -",
        "0 2 - - - 1 - 3/3 -",
        "0 0 875 MERGED PASS 0 - 3/3 -",
        "0 0 875 MERGED PASS 1 Tests 3/3 -",
        "0 0 9 OPEN PASS 1 - 3/3 -",
        "0 0 875 MERGED PASS 1 - none -",
        "0 0 - - - 1 - none -",
        "0 0 875 MERGED PASS 1 - - -",
    ] {
        let line = format!("busy 0 0 0 0 1 {v}");
        assert_eq!(
            finished(&r, &line),
            wb(&r, &format!("'' {line}")).is_empty(),
            "{v}"
        );
    }
}

#[test]
fn a_green_pr_that_conflicts_with_the_default_branch_is_stalled_whatever_the_status() {
    // 2026-10-28: five PRs conflicted on the unity-core pin while reading "WORKING shell".
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x yes"),
        "STALLED PR #1092 conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "busy 0 0 1 0 1 2 0 1099 OPEN PASS 1 - - - yes"),
        "STALLED PR #1099 conflicts with the default branch"
    );
    // an ask still outranks it: the human is needed first
    assert_eq!(
        b(&r, "busy 0 1 0 0 1 0 0 1099 OPEN PASS 1 - - - yes"),
        "NEEDS 1 pending ask(s)"
    );
    // unknown or clean sync, or a conflict with no open PR, changes nothing
    assert_eq!(
        b(&r, "shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x -"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x no"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "busy 0 0 0 0 1 3 0 - - - 1 - - - yes"),
        "WORKING busy"
    );
}

#[test]
fn a_merged_pr_suspected_of_turning_a_nightly_red_is_stalled_not_landed() {
    let r = conf();
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 'Tests @f1602292 (#875)'"
        ),
        "STALLED nightly red after PR #875: Tests @f1602292 (#875)"
    );
    // a nightly red wins over a dirty tree: fixing it comes first
    has(
        b(&r, "idle 0 0 0 30 1 2 0 875 MERGED PASS 1 'Tests'"),
        "STALLED nightly red",
    );
    has(
        b(&r, "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/2 'ship it'"),
        "LANDED PR #875 merged, tree clean",
    );
}

#[test]
fn an_open_pr_is_stalled_when_red_or_green_unmerged_working_while_ci_runs() {
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 1 9 OPEN FAIL 1"),
        "STALLED PR #9 CI red"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 1 9 OPEN PASS 1"),
        "STALLED PR #9 green, not merged"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 1 9 OPEN PENDING 1"),
        "WORKING PR #9 CI running"
    );
}

#[test]
fn a_green_pr_a_second_agent_failed_is_never_green_unmerged() {
    // ar-5286: DONE once its item moved on, else the fix is here.
    let r = conf();
    let row = "idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - -";
    assert_eq!(
        b(&r, &format!("{row} 'moved:s moved on (queued)' 'failed validate-s-abc'")),
        "DONE PR #9 failed validation (validate-s-abc), its item went back to the queue with the findings"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 2 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (queued)' 'failed validate-s-abc'"
        ),
        "STALLED PR #9 failed validation (validate-s-abc), its item went back to the queue, and work here is outside the PR"
    );
    assert_eq!(
        b(&r, &format!("{row} 'own:s,t' 'failed validate-s-abc'")),
        "STALLED PR #9 failed validation (validate-s-abc): fix its findings (agent-queue show s) and push"
    );
    assert_eq!(
        b(
            &r,
            &format!("{row} 'own:s' \"validate-s-abc, a second agent's review\"")
        ),
        "WORKING PR #9 waiting on validate-s-abc, a second agent's review"
    );
}

#[test]
fn a_dirty_reason_names_its_files_so_the_nudge_says_what_to_land_or_restore() {
    // 2026-11-04: agent-18 read "1 dirty file(s) left" and guessed; the file was a re-imported submodule.
    let r = conf();
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library"
        ),
        "STALLED PR #875 merged, 1 dirty file(s) left (External/asset-library)"
    );
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 5 0 - - - 1 - - - no jobs 'a b.txt, c, d, +2 more'"
        ),
        "STALLED 5 dirty file(s) (a b.txt, c, d, +2 more), no PR"
    );
    assert_eq!(
        wb(
            &r,
            "'' busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library"
        ),
        "1 dirty file(s) (External/asset-library)"
    );
    // a session that checks its own row reads the same verdict with names as without
    assert!(!finished(
        &r,
        "busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library"
    ));
}

#[test]
fn a_pending_ask_is_needs_whatever_the_status_one_still_working_past_it_reads_carrying_on() {
    // 2026-10-28: agent-12's ask sat 14h behind "WORKING busy", so it never reached the human.
    let r = conf();
    let on = "NEEDS 1 pending ask(s), carrying on";
    assert_eq!(b(&r, "busy 0 1 0 0 1 0 0 - - - 1"), on);
    assert_eq!(
        b(&r, "shell 0 2 0 5 1 3 0 - - - 1"),
        "NEEDS 2 pending ask(s), carrying on"
    );
    assert_eq!(b(&r, "shell 0 1 0 30 1 0 0 - - - 1 - - - - gate"), on);
    // negative controls: a stale gate shell, a non-gate shell, a heavy child, idle, and a prompt
    let off = "NEEDS 1 pending ask(s)";
    assert_eq!(b(&r, "shell 0 1 0 130 1 0 0 - - - 1 - - - - gate"), off);
    assert_eq!(b(&r, "shell 0 1 0 30 1 0 0 - - - 1 - - - - none"), off);
    assert_eq!(b(&r, "idle 0 1 1 0 1 0 0 - - - 1"), off);
    assert_eq!(b(&r, "idle 0 1 0 0 1 0 0 - - - 1"), off);
    assert_eq!(
        b(&r, "waiting 0 1 0 0 1 0 0 - - - 1"),
        "NEEDS waiting on a prompt or permission"
    );
}

#[test]
fn no_pr_on_the_branch_but_the_transcripts_own_prs_all_merged_the_plan_decides() {
    // 2026-11-05 hub/dotfiles:9 read UNCLEAR for 7h after #975 merged: a main checkout lands from worktrees.
    let r = conf();
    let clean = "idle 0 0 0 30 1 0 0 - - - 1";
    assert_eq!(
        b(&r, &format!("{clean} - - - - - - '#975'")),
        "DONE clean, nothing on the branch, its PRs #975 merged, no plan file, its PR landed"
    );
    assert_eq!(
        b(&r, &format!("{clean} - 1/2 'Phase 2' - - - '#975,#976'")),
        "LANDED clean, nothing on the branch, its PRs #975,#976 merged, next phase: Phase 2"
    );
    // no PRs of its own (a conversation) is the human's CHAT
    assert_eq!(
        b(&r, &format!("{clean} - - - - - - -")),
        "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
    );
    // dirty still wins
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 3 0 - - - 1 - - - - - - '#975'"),
        "STALLED 3 dirty file(s), no PR"
    );
    assert!(finished(&r, &format!("{clean} - - - - - - '#975'")));
    assert_eq!(wb(&r, &format!("'' {clean} - - - - - - '#975'")), "");
    assert_eq!(
        wb(&r, &format!("'' {clean} - - - - - - -")),
        "no plan file and nothing merged"
    );
    // ar-165: a merged PR of its own beside an unsettled one (landed stays -) names the merge, never "nothing merged"
    assert_eq!(
        wb(&r, &format!("'' {clean} - - - - - - - - - - '#7,#9'")),
        "no plan file and only #7,#9 merged"
    );
    assert_eq!(
        wb(&r, &format!("'' {clean} - none - - - - - - - - '#7'")),
        "plan has no ## Phases checklist and only #7 merged"
    );
}

#[test]
fn the_plan_decides_once_nothing_is_unlanded_all_ticked_is_done_one_left_is_landed() {
    let r = conf();
    let merged = "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 -";
    assert_eq!(
        b(&r, &format!("{merged} 3/3 -")),
        "DONE PR #875 merged, tree clean, all 3 phases done"
    );
    assert_eq!(
        b(&r, &format!("{merged} 2/3 'Phase 3: rollout'")),
        "LANDED PR #875 merged, tree clean, next phase: Phase 3: rollout"
    );
    // a plan with no checklist, or no plan file, is one phase: its merged PR finishes it
    assert_eq!(
        b(&r, &format!("{merged} none -")),
        "DONE PR #875 merged, tree clean, single-phase plan, its PR landed"
    );
    assert_eq!(
        b(&r, &format!("{merged} - -")),
        "DONE PR #875 merged, tree clean, no plan file, its PR landed"
    );
    // with nothing merged there is no landed phase to go on
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - none -"),
        "LANDED clean, nothing on the branch, plan has no ## Phases checklist"
    );
    // no PR and a clean tree: the plan decides the same way (a phase landed from main)
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - 1/4 'docs'"),
        "LANDED clean, nothing on the branch, next phase: docs"
    );
    has(b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - 4/4 -"), "DONE clean");
}

#[test]
fn a_plan_whose_unchecked_phases_are_queue_items_is_done_once_this_phase_lands() {
    let r = conf();
    let row = "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'queued:x-p2,x-p3'";
    assert_eq!(
        b(&r, row),
        "DONE PR #875 merged, tree clean, its next phases are queue items: x-p2,x-p3"
    );
    assert!(finished(&r, row));
    assert_eq!(wb(&r, &format!("'' {row}")), "");
    // unlanded work still comes first
    has(
        b(
            &r,
            "idle 0 0 0 30 1 2 0 875 MERGED PASS 1 - 1/3 'queued:x-p2'",
        ),
        "STALLED PR #875 merged, 2 dirty file(s) left",
    );
}

#[test]
fn nothing_open_is_part_of_done_an_ask_plan_mode_a_prompt_or_unlanded_work_blocks_it() {
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 1 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "NEEDS 1 pending ask(s)"
    );
    assert_eq!(
        b(&r, "waiting 1 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "NEEDS plan awaiting approval"
    );
    has(
        b(&r, "waiting 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "NEEDS waiting",
    );
    has(
        b(&r, "idle 0 0 0 30 1 1 0 875 MERGED PASS 1 - 3/3 -"),
        "STALLED",
    );
    has(
        b(&r, "idle 0 0 0 30 1 0 0 875 MERGED PASS 0 - 3/3 -"),
        "STALLED",
    );
    has(
        b(&r, "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 'Tests' 3/3 -"),
        "STALLED",
    );
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "WORKING idle 19m"
    );
}

#[test]
fn session_finished_is_dones_work_half_it_ignores_status_plan_mode_heavy_and_idle() {
    // mid-turn self-check: the row reads WORKING busy, the work is finished all the same
    let r = conf();
    assert_eq!(
        b(&r, "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "WORKING busy"
    );
    assert!(finished(&r, "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -"));
    assert!(finished(&r, "waiting 1 0 1 0 1 0 0 - - - 1 - 2/2 -"));
    // the work conditions still block it
    for blocked in [
        "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 2/3 'Phase 3'",
        "busy 0 1 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -",
        "busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 -",
        "busy 0 0 0 0 1 0 2 - - - 1 - 3/3 -",
        "busy 0 0 0 0 1 0 0 875 MERGED PASS 0 - 3/3 -",
        "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 'Tests' 3/3 -",
        "busy 0 0 0 0 1 0 0 9 OPEN PASS 1 - 3/3 -",
        "busy 0 0 0 0 1 0 0 - - - 1 - none -",
    ] {
        assert!(!finished(&r, blocked), "{blocked}");
    }
    assert!(finished(
        &r,
        "busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - none -"
    ));
}

#[test]
fn a_conflict_on_a_red_or_running_pr_stays_in_its_other_bucket_named_in_the_reason() {
    // 2026-11-02: ~30 PRs drew 55 conflict nudges in 6h, most of them red or still gating.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 1092 OPEN FAIL 1 - 1/3 x yes"),
        "STALLED PR #1092 CI red, conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 1092 OPEN PENDING 1 - 1/3 x yes"),
        "WORKING PR #1092 CI running, conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "busy 0 0 0 0 1 0 0 1092 OPEN FAIL 1 - 1/3 x yes"),
        "WORKING busy, conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 5 1 0 0 1092 OPEN PENDING 1 - 1/3 x yes"),
        "WORKING shell, conflicts with the default branch"
    );
    // no checks: ready once the session is idle past FLEET_IDLE_MIN, not before
    assert_eq!(
        b(&r, "busy 0 0 0 0 1 0 0 1092 OPEN NONE 1 - 1/3 x yes"),
        "WORKING busy, conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 1092 OPEN NONE 1 - 1/3 x yes"),
        "WORKING idle 19m, conflicts with the default branch"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 20 1 0 0 1092 OPEN NONE 1 - 1/3 x yes"),
        "STALLED PR #1092 conflicts with the default branch"
    );
}

#[test]
fn merged_is_landed_only_with_a_clean_tree_and_nothing_after_the_pr() {
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 2 0 875 MERGED PASS 1"),
        "STALLED PR #875 merged, 2 dirty file(s) left"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 3 875 MERGED PASS 0"),
        "STALLED commits after merged PR #875"
    );
    // ahead of main after a squash merge is normal and does not block LANDED
    has(
        b(&r, "idle 0 0 0 30 1 0 3 875 MERGED PASS 1 - 1/2 'ship it'"),
        "LANDED",
    );
}

#[test]
fn a_background_shell_is_working_until_fleet_shell_stale_min_then_the_facts_decide() {
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 119 1 0 0 875 MERGED PASS 1 - 2/3 x"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x"),
        "LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m"
    );
    let short = Rule {
        stale_min: 30,
        ..conf()
    };
    assert_eq!(
        b(&short, "shell 0 0 0 45 1 2 0 - - - 1 - 1/2 x"),
        "STALLED 2 dirty file(s), no PR, background shell idle over 30m"
    );
}

/// A detached-gate row: its words up to the open job (17th), the seven after it, and what it reads with no wake-up (25th: none).
const RED: &str = "idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x -";
const TAIL: &str = "- - - - - - -";
const NOTHING_WAKES: &str = "WORKING gate running detached, nothing wakes the session when it ends";

#[test]
fn an_idle_session_whose_gate_runs_detached_waits_as_a_gate_shell_does() {
    // ar-1085, unity-core-playground-agent-3 (run 42525454189): ci-gate.sh ran on with & after its Bash call
    // returned, so Claude read idle and the row read STALLED. The 25th word is the next wake-up, none when none.
    let r = conf();
    let (red, tail, nothing) = (RED, TAIL, NOTHING_WAKES);
    assert_eq!(b(&r, &format!("{red} gate {tail} none")), nothing);
    assert_eq!(
        b(&r, &format!("{red} test {tail} none")),
        "WORKING test running detached, nothing wakes the session when it ends"
    );
    assert_eq!(
        b(
            &r,
            &format!("{red} gate {tail} 'a ScheduleWakeup at Fri 10:00'")
        ),
        "WORKING gate running detached, its next wake-up is a ScheduleWakeup at Fri 10:00"
    );
    // a wait the facts already name reads as that wait
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 25 1 0 0 9 OPEN PENDING 1 - 1/2 x - gate {tail} none")
        ),
        "WORKING PR #9 CI running"
    );
}

#[test]
fn a_detached_gate_goes_stale_past_fleet_shell_stale_min_unless_it_waits_in_the_landing_queue() {
    // ar-1085, the same rows: past the stale minutes, beside an ask or a finished plan, and with no detached process.
    let r = conf();
    let (red, tail, nothing) = (RED, TAIL, NOTHING_WAKES);
    // a landing-queue gate outlasts FLEET_SHELL_STALE_MIN by design; any other is stale past it
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 300 1 0 0 9 OPEN FAIL 1 - 1/2 x - queue {tail} none")
        ),
        nothing
    );
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 120 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate {tail} none")
        ),
        "STALLED PR #9 CI red, detached gate idle over 120m"
    );
    // an ask still reads carrying on, and a finished plan is not waiting on it
    assert_eq!(
        b(
            &r,
            &format!("idle 0 1 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate {tail} none")
        ),
        "NEEDS 1 pending ask(s), carrying on"
    );
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - gate {tail} none")
        ),
        "DONE PR #875 merged, tree clean, all 3 phases done, detached gate still running"
    );
    // negative controls: no detached process, and a subagent's own wait
    assert_eq!(
        b(&r, &format!("{red} gate {tail} -")),
        "STALLED PR #9 CI red"
    );
    assert_eq!(
        b(&r, &format!("{red} agent {tail} none")),
        "WORKING subagent running"
    );
}

#[test]
fn a_shell_running_a_unity_authoring_build_reads_working_a_plain_job_stalled() {
    // ar-2061, 2026-11-12: unity-core-playground agent-8 (37m) and agent-9 (29m) waited on the Unity slot
    // flock in scripts/authoring/unity-method.sh and read "background shell is not a gate or test".
    let r = conf();
    let row = "875 MERGED PASS 1 - 2/3 x -";
    assert_eq!(
        b(&r, &format!("shell 0 0 0 37 1 0 0 {row} build")),
        "WORKING shell"
    );
    // negative controls: the same minutes on a plain job, and a build past the stale threshold
    has(
        b(&r, &format!("shell 0 0 0 37 1 0 0 {row} jobs")),
        "background shell is not a gate or test",
    );
    has(
        b(&r, &format!("shell 0 0 0 200 1 0 0 {row} build")),
        "background shell idle over 120m",
    );
}

#[test]
fn a_live_landing_queue_gate_is_working_past_fleet_shell_stale_min() {
    // ar-2346, 2026-11-13: agents 25, 37, 40 and 68 each ran a gate waiting for its landing turn behind
    // another PR (checks every 120s, gives up after 280m); the row read idle over 120m.
    let r = conf();
    assert_eq!(
        b(
            &r,
            "shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 2/3 x - queue"
        ),
        "WORKING shell"
    );
    // negative controls: the same minutes on a plain gate, and a finished plan, still read as before
    assert_eq!(
        b(&r, "shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 2/3 x - gate"),
        "LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m"
    );
    assert_eq!(
        b(
            &r,
            "shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 3/3 - - queue"
        ),
        "DONE PR #875 merged, tree clean, all 3 phases done, background shell still running"
    );
}

#[test]
fn live_checkout_descendants_keep_a_shell_working_while_an_idle_sleep_loop_stays_stalled() {
    // ar-1065. Which processes read checkout: probes.rs a_live_checkout_below_the_claude_reads_checkout_and_a_sleep_loop_reads_nothing.
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 33 1 2 0 - - - 1 - 1/2 x - checkout"),
        "WORKING shell"
    );
    // a still-live operation keeps the same stale-shell limit as gates and tests
    assert_eq!(
        b(&r, "shell 0 0 0 120 1 2 0 - - - 1 - 1/2 x - checkout"),
        "STALLED 2 dirty file(s), no PR, background shell idle over 120m"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 33 1 2 0 - - - 1 - 1/2 x - jobs"),
        "STALLED 2 dirty file(s), no PR, background shell is not a gate or test"
    );
}

#[test]
fn a_finished_plan_is_done_past_fleet_idle_min_even_with_a_background_shell() {
    // 2026-10-27: hub/dotfiles:1 sat 5/5 for over an hour as WORKING shell, never told to wind down.
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "DONE PR #875 merged, tree clean, all 3 phases done, background shell still running"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "WORKING shell"
    );
    // an open ask is not finished, and it is the human's, not the shell's
    assert_eq!(
        b(&r, "shell 0 1 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -"),
        "NEEDS 1 pending ask(s)"
    );
}

#[test]
fn a_next_phase_a_live_cron_runs_reads_working_not_landed() {
    // ar-2449: the same row with no cron stays LANDED.
    let r = conf();
    let clean = "idle 0 0 0 30 1 0 0 - - - 1 - 1/3 'P3 land today' - - - - - -";
    assert_eq!(
        b(&r, &format!("{clean} yes")),
        "WORKING clean, nothing on the branch, a live cron runs its next phase: P3 land today"
    );
    assert_eq!(
        b(&r, &format!("{clean} -")),
        "LANDED clean, nothing on the branch, next phase: P3 land today"
    );
    // the same through a merged PR
    assert_eq!(
        b(
            &r,
            "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'P3 land today' - - - - - - yes"
        ),
        "WORKING PR #875 merged, tree clean, a live cron runs its next phase: P3 land today"
    );
    // a cron does not hide unlanded work, an open ask or a finished plan
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 3 0 - - - 1 - 1/3 'P3' - - - - - - yes"),
        "STALLED 3 dirty file(s), no PR"
    );
    has(
        b(&r, "idle 0 1 0 30 1 0 0 - - - 1 - 1/3 'P3' - - - - - - yes"),
        "NEEDS",
    );
    has(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1 - 3/3 - - - - - - - yes"),
        "DONE",
    );
}

#[test]
fn a_parked_session_is_parked_whatever_its_facts_so_it_is_never_nudged() {
    // An ask, dirty files, a conflicting open PR and an unfinished plan all lose to the park.
    assert_eq!(
        b(&conf(), "parked 0 2 1 99 1 4 0 9 OPEN PASS 1 - 1/3 x yes"),
        "PARKED claude exited to save usage; claude-acct unpark resumes it"
    );
}

#[test]
fn a_headless_runs_replay_is_done_whatever_its_facts_until_reap_closes_it() {
    // agent-core status done: the same loaded facts lose to the finished run's replay.
    assert_eq!(
        b(&conf(), "done 0 2 1 99 1 4 0 9 OPEN PASS 1 - 1/3 x yes"),
        "DONE headless run ended; its window shows the transcript until fleet-dispatch reap closes it"
    );
}

#[test]
fn a_clean_session_with_no_plan_pr_or_item_is_chat_and_so_is_one_outside_git() {
    // 2026-11-05: hub/dotfiles:3 and :17, the human's own Q&A, read UNCLEAR and were escalated once
    // and never acted on. CHAT names whose they are; the close verdict waits FLEET_IDLE_CLOSE_MIN.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 - - - 1"),
        "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 30 0 0 0 - - - 1"),
        "CHAT not in a git repo"
    );
    // not finished, so a self-initiated /wind-down auto refuses it; only the shepherd's CHAT nudge closes it
    assert!(!finished(&r, "idle 0 0 0 30 1 0 0 - - - 1"));
    // under FLEET_IDLE_MIN it is still WORKING: the human may be mid-thought
    assert_eq!(b(&r, "idle 0 0 0 5 1 0 0 - - - 1"), "WORKING idle 5m");
}

#[test]
fn a_queue_item_decides_a_clean_planless_branch_moved_on_done_running_here_stalled() {
    // 2026-11-05: agent-21's item was requeued and agent-26's moved on; both read UNCLEAR for a day
    let r = conf();
    let clean = "idle 0 0 0 30 1 0 0 - - - 1 - - - - - - -";
    let q = "'moved:dbr-p8 moved on (queued)'";
    assert_eq!(
        b(&r, &format!("{clean} {q}")),
        "DONE clean, nothing on the branch, no plan file, its item dbr-p8 moved on (queued)"
    );
    assert!(finished(&r, &format!("{clean} {q}")));
    assert_eq!(wb(&r, &format!("'' {clean} {q}")), "");
    assert_eq!(
        b(&r, &format!("{clean} own:dbr-p8")),
        "STALLED clean, nothing on the branch, no plan file, its item dbr-p8 is running here"
    );
    assert!(!finished(&r, &format!("{clean} own:dbr-p8")));
    assert_eq!(
        wb(&r, &format!("'' {clean} own:dbr-p8")),
        "no plan file and nothing merged; its item dbr-p8 is running here"
    );
    // unlanded work and a plan still win over the item
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 30 1 3 0 - - - 1 - - - - - - - {q}")
        ),
        "STALLED 3 dirty file(s), no PR"
    );
    assert_eq!(
        b(
            &r,
            &format!("idle 0 0 0 30 1 0 0 - - - 1 - 1/2 'Phase 2' - - - - {q}")
        ),
        "LANDED clean, nothing on the branch, next phase: Phase 2"
    );
    // a removed worktree has nothing left to land
    assert_eq!(
        b(&r, "idle 0 0 0 30 gone 0 0 - - - 1"),
        "DONE its worktree was removed"
    );
    assert!(finished(&r, "idle 0 0 0 30 gone 0 0 - - - 1"));
    assert_eq!(wb(&r, "'' idle 0 0 0 30 gone 0 0 - - - 1"), "");
    assert_eq!(b(&r, "idle 0 0 0 5 gone 0 0 - - - 1"), "WORKING idle 5m");
}

#[test]
fn a_deferred_phase_counts_as_done_every_phase_done_or_queued_holds_the_item_open() {
    // ar-2244, 2026-11-13 agent-32, fuzzy-napping-music-p3: the session parked its phase with [-]
    // under a board row. plan_phases reading [-] as done is plan-phases.sh's, still in its bats case.
    assert_eq!(
        b(
            &conf(),
            "idle 0 0 0 30 1 0 0 2337 MERGED PASS 1 - 2/2 - - - - - own:fuzzy-napping-music-p3"
        ),
        "STALLED PR #2337 merged, tree clean, its item fuzzy-napping-music-p3 is still open with every phase done or queued"
    );
}

#[test]
fn a_missing_recorded_plan_is_stalled_never_done_unless_its_item_moved_on() {
    // ar-2368
    let r = conf();
    let merged = "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing -";
    assert_eq!(
        b(&r, merged),
        "STALLED PR #875 merged, tree clean, its plan file is missing"
    );
    assert!(!finished(&r, merged));
    assert_eq!(wb(&r, &format!("'' {merged}")), "its plan file is missing");
    // an item still running here is never read as every phase done or queued
    assert_eq!(
        wb(
            &r,
            "'' idle 0 0 0 30 1 0 0 - - - 1 - missing - - - - - own:x-1"
        ),
        "its plan file is missing; its item x-1 is running here"
    );
    // negative control: no plan recorded at all is still one phase, DONE once its PR merged
    assert_eq!(
        b(&r, "idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - - -"),
        "DONE PR #875 merged, tree clean, no plan file, its PR landed"
    );
    // an item that moved on took the work with it
    let moved = "idle 0 0 0 30 1 0 0 - - - 1 - missing - - - - - 'moved:x-1 moved on (done)'";
    assert_eq!(
        b(&r, moved),
        "DONE clean, nothing on the branch, its plan file is missing, its item x-1 moved on (done)"
    );
    assert_eq!(wb(&r, &format!("'' {moved}")), "");
}

#[test]
fn a_background_shell_waits_fleet_shell_stale_min_only_on_a_gate_a_test_or_a_subagent() {
    // 2026-11-03: 13 of 24 "WORKING shell" sessions waited on no gate or test, idle up to 107m.
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs"),
        "LANDED PR #875 merged, tree clean, next phase: x, background shell is not a gate or test"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 2 0 - - - 1 - 1/2 x - none"),
        "STALLED 2 dirty file(s), no PR, background shell is not a gate or test"
    );
    // negative controls: real waits, unknown class (an older agent-panel) and under FLEET_IDLE_MIN
    for job in ["gate", "test", "agent", "human", "-"] {
        assert_eq!(
            b(
                &r,
                &format!("shell 0 0 0 90 1 0 0 875 MERGED PASS 1 - 2/3 x - {job}")
            ),
            "WORKING shell",
            "{job}"
        );
    }
    assert_eq!(
        b(&r, "shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs"),
        "WORKING shell"
    );
}

#[test]
fn a_background_subagent_is_working_over_this_trees_finished_facts_until_fleet_shell_stale_min() {
    // ar-69, 2026-11-03: agent-10 read DONE and agent-56 LANDED while a background subagent worked a phase
    // in its own worktree; Claude leaves a session idle, not shell, for a subagent.
    let r = conf();
    assert_eq!(
        b(&r, "idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - agent"),
        "WORKING subagent running"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 119 1 0 0 875 MERGED PASS 1 - 2/3 x - agent"),
        "WORKING subagent running"
    );
    assert_eq!(
        b(&r, "idle 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x - agent"),
        "LANDED PR #875 merged, tree clean, next phase: x, subagent running over 120m"
    );
    assert_eq!(
        b(&r, "idle 0 1 0 25 1 0 0 - - - 1 - - - - agent"),
        "NEEDS 1 pending ask(s), carrying on"
    );
    // a finished plan's shell waits on a subagent before DONE
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - agent"),
        "WORKING shell"
    );
    assert_eq!(
        b(
            &r,
            "shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 3/3 - - agent"
        ),
        "DONE PR #875 merged, tree clean, all 3 phases done, background shell idle over 120m"
    );
    // negative controls: an idle session with any other open job, or under FLEET_IDLE_MIN, and a
    // finished plan's shell on a plain job
    for job in ["jobs", "none", "gate", "-"] {
        assert_eq!(
            b(
                &r,
                &format!("idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - {job}")
            ),
            "DONE PR #875 merged, tree clean, all 3 phases done",
            "{job}"
        );
    }
    assert_eq!(
        b(&r, "idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 - - agent"),
        "WORKING idle 19m"
    );
    // and a gate or test left running past a finished plan is not its work
    for job in ["jobs", "gate", "test"] {
        assert_eq!(
            b(
                &r,
                &format!("shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - {job}")
            ),
            "DONE PR #875 merged, tree clean, all 3 phases done, background shell still running",
            "{job}"
        );
    }
}

#[test]
fn a_sessions_own_background_ansible_playbook_apply_reads_as_a_build_wait_not_a_plain_job() {
    // ar-8686, 2026-12-09 agent-8 (ucp-4535): an arc-pool apply ran in the background and drew a LANDED nudge.
    // Which process reads build: waits.rs live_wait_reads_the_shipped_conf_lines_at_the_start_of_an_argv.
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - build"),
        "WORKING shell"
    );
    has(
        b(&r, "shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs"),
        "background shell is not a gate or test",
    );
}

#[test]
fn a_silent_agent_land_is_a_queue_gate_whatever_its_output_age() {
    // ar-2244, 2026-11-13: agent-1 (#2421 queued behind #2514), agent-13 and agent-3 read "background shell
    // idle over 120m": agent-land waits on a queued run with no limit. The process: waits.rs live_wait_reads_a_session_checkouts_gates.
    assert_eq!(
        b(
            &conf(),
            "shell 0 0 0 300 1 0 0 2421 OPEN PEND 1 - 2/3 x - queue"
        ),
        "WORKING shell"
    );
}

#[test]
fn a_shell_waiting_on_itself_is_not_working_and_is_a_blocker_on_the_row() {
    // ar-1118, 2026-11-09 agent-51: a shell waited 100m on tail --pid=<its own pid> while the row read WORKING.
    // the reason is the rule's HUNG_REASON (defaults.conf); the test rule's is HUNG
    let r = conf();
    // an open green PR, 25m idle: a real gate would read WORKING shell
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - gate"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung"),
        "STALLED PR #875 green, not merged, HUNG"
    );
    // just ended a turn: not yet
    assert_eq!(
        b(&r, "shell 0 0 0 19 1 0 0 875 OPEN PASS 1 - 2/3 next - hung"),
        "WORKING shell"
    );
    has(
        wb(
            &r,
            "'' shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung",
        ),
        "HUNG",
    );
    // negative controls: any other job names no such blocker, nor does a session that is not in a shell
    for line in [
        "'' shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - gate",
        "'' idle 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung",
    ] {
        let got = wb(&r, line);
        assert!(!got.contains("HUNG"), "{line}: {got}");
    }
    // a finished plan is DONE and told to stop its shell: not a blocker
    assert_eq!(
        wb(
            &r,
            "'' shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - hung"
        ),
        ""
    );
}

#[test]
fn self_wait_reads_a_tail_pid_on_another_process_as_an_event_wait_and_the_row_stays_working() {
    // ar-2426 and ar-5664: a `tail --pid <pid>` on another process, or a background `gh event listen`, is the
    // event wait the rules ask for. Which process reads wait: waits.rs tail_wait_tells_a_deadlock_from_an_event_wait.
    let r = conf();
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - wait"),
        "WORKING shell"
    );
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 OPEN PENDING 1 - 1/3 x - wait"),
        "WORKING shell"
    );
    // past FLEET_SHELL_STALE_MIN it is bucketed on its facts, as a gate is
    assert_eq!(
        b(&r, "shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x - wait"),
        "LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m"
    );
    // negative control: a shell the transcript could not class, with no such tail, is still not a wait
    assert_eq!(
        b(&r, "shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs"),
        "LANDED PR #875 merged, tree clean, next phase: x, background shell is not a gate or test"
    );
}

// The classifier rows of tests/unit/fleet_sessions/fleet_sessions_items.bats (ar-11843).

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
