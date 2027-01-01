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
    // an ask still outranks the bucket, but names the conflict so the PR is nudged too (ar-12104)
    assert_eq!(
        b(&r, "busy 0 1 0 0 1 0 0 1099 OPEN PASS 1 - - - yes"),
        "NEEDS 1 pending ask(s), PR #1099 conflicts with the default branch"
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
    // ar-1085, unity-core-playground-agent-3 (run 42525454189): a gate ran on with & after its Bash call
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
fn a_detached_gate_goes_stale_past_fleet_shell_stale_min_unless_it_is_a_queue_gate() {
    // ar-1085, the same rows: past the stale minutes, beside an ask or a finished plan, and with no detached process.
    let r = conf();
    let (red, tail, nothing) = (RED, TAIL, NOTHING_WAKES);
    // a queue gate outlasts FLEET_SHELL_STALE_MIN by design; any other is stale past it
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
fn a_live_queue_gate_is_working_past_fleet_shell_stale_min() {
    // ar-2346, 2026-11-13: agents 25, 37, 40 and 68 each ran a gate waiting for its landing turn; the row read
    // idle over 120m.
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
    // ar-12715: a pane gone with another session on its window (facts::vacated_lines) loses the same way
    assert_eq!(
        b(&conf(), "gone 0 2 1 99 1 4 0 9 OPEN PASS 1 - 1/3 x yes"),
        "PARKED its pane is gone and its window holds another session; nothing to nudge or unpark"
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
    // under a board row. plan-phases reading [-] as done is plans.rs's, pinned by its tests.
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
    for job in ["gate", "test", "wait", "agent", "human", "-"] {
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

#[test]
fn a_gate_run_of_a_bash_c_event_wait_idle_past_the_stale_limit_is_a_gate_not_stalled() {
    // ar-13449: unity-core-agent-1 on PR #1418, 2027-01-01. The `-c` in the gate-run's argv hid its mark, so the row
    // read by its `gh event listen` child and shepherd nudged it. Shepherd nudges a STALLED row, never a WORKING one.
    use super::super::{row, waits};
    let marked = "7\tfleet-sessions gate-run 14h bash -c gh event listen; x \n";
    let below = "8\ttimeout 14h bash -c gh event listen; x \n9\tgh event listen \n";
    let bucket = |procs: &str, class: &str| {
        let procs = waits::wait_procs(procs, "");
        let job = row::row_waits(
            &row::WaitRow {
                plan: false,
                status: "shell",
                doing: "-",
                local: true,
                me: false,
                listed: false,
                ojob: class,
            },
            || waits::live_wait(&procs, "agent-land", "/no/conf"),
            || None,
            || Some("wait"),
        )
        .ojob;
        b(
            &conf(),
            &format!("shell 0 0 0 400 1 0 0 1418 OPEN PASS 1 - 2/3 x - {job}"),
        )
    };
    for class in ["jobs", "none", "gate", "test", "build"] {
        let got = bucket(&format!("{marked}{below}"), class);
        assert_eq!(got, "WORKING shell", "{class}");
    }
    // negative control: the same wait with no mark goes stale
    let got = bucket(below, "jobs");
    assert!(got.starts_with("STALLED "), "{got}");
    has(got, "background shell idle over 120m");
}

mod items;
