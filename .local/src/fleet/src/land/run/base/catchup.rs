//! The catch-up before the checks, and the merge-up push itself, over a scripted checkout and forge
//! (`test_util::calls`). These were agent_land_head_catchup*.bats cases, which ran the agent-land binary over git and
//! gh stubs on PATH for the same verdicts.

use super::super::checks::flow::{
    checks_failed, LISTED, NEWER_RUNS, OPEN_COUNT, STALE_READ, WATCH,
};
use super::super::tests::{green, scripted, HEAD};
use super::super::Land;
use super::CATCHUP_WAITS;
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;

pub(in crate::land::run) const FETCH: &str = "agent-core forge fetch . 0 origin";
pub(in crate::land::run) const BEHIND: &str = "rev-list --count HEAD..origin/main";
pub(super) const TRIAL: &str = "merge-tree --write-tree HEAD origin/main";
pub(super) const MERGE: &str = "git merge -q --no-edit";
pub(super) const MARKED_MERGE: &str =
    "git merge -q --no-edit -m Merge origin/main into pr-42 -m Landing: agent-land origin/main";
pub(super) const ABORT: &str = "git merge --abort";
pub(super) const PUSH: &str = "git push -q origin HEAD:refs/heads/pr-42";
pub(super) const MERGEABLE: &str = "headRefOid,mergeable";
pub(super) const OPEN_PENDING: &str = "pr-open-pending";
pub(super) const LAND_FAILED: &str = "--action land-failed";
/// The head's own checks as head_checks_live reads them: "live", "stale" or "none".
pub(super) const LIVE: &str = "pr checks 42 --json bucket";
/// The merge base of HEAD and the base.
pub(super) const MB: &str = "basebasebasebase";
pub(super) const HEAD_FILES: &str = "diff --name-only --no-renames basebasebasebase HEAD";
pub(super) const BASE_FILES: &str = "diff --name-only --no-renames HEAD...origin/main";
pub(super) const AHEAD: &str = "merge-base --is-ancestor origin/main HEAD";
pub(super) const MERGED_UP: &str = "rev-parse -q --verify HEAD^2";

/// The checkout and forge every catch-up reads, after the test's own rules (the first rule that matches answers): the
/// fetch, a clean trial merge, no file changed on either side (and no readable hunk), no landing in flight, a merge
/// and push that go through, the pushed head read MERGEABLE, no submodule to follow, and a head that is no merge-up.
pub(super) fn repo(s: &Script) {
    s.ok(FETCH, "").ok(TRIAL, "tree").ok(AHEAD, "");
    s.ok("merge-base HEAD origin/main", MB);
    s.ok("git diff --name-only", "").ok("git diff -U0", "");
    s.ok("log -1 --format=%B", "own work");
    s.ok(OPEN_PENDING, "");
    s.ok(MERGE, "").ok(PUSH, "");
    s.ok(MERGEABLE, &format!("{HEAD} MERGEABLE"));
    s.on("rev-parse --show-toplevel", 1, "", "");
    s.on(MERGED_UP, 1, "", "");
    s.ok(LAND_FAILED, "");
}

/// Reads of how far HEAD is behind the base, one count a read.
pub(super) fn behind(s: &Script, counts: &[&str]) {
    for n in counts {
        s.ok(BEHIND, n);
    }
}

/// The files the head and the base's move change.
pub(super) fn files(s: &Script, head: &str, base: &str) {
    s.ok(HEAD_FILES, head).ok(BASE_FILES, base);
}

/// A move on a file the head changes, with no readable hunk, which counts as near: a moved base is merged up and
/// re-checked on any base (own_lines_move).
pub(super) fn own_lines_move(s: &Script) {
    files(s, ".local/bin/agent-land", ".local/bin/agent-land");
}

/// A landing of PR 42 from its head branch pr-42 on a base with POLICY.
pub(super) fn landing(s: &Script, policy: &str) -> Land {
    let mut l = scripted(s, policy);
    l.c.head_ref = "pr-42".into();
    l.k.poll = 0;
    l
}

/// A base with no strict checks.
pub(super) const LOOSE: &str = "strict no";

/// A base with strict checks, which refuses a head behind it.
pub(super) const STRICT: &str = "strict yes";
/// The other PR's merge base with the base, and its changed files.
const THEIR_MB: &str = "merge-base 5050505050505050 origin/main";
const THEIR_FILES: &str = "diff --name-only --no-renames theirbase0000000 5050505050505050";
/// The other PR's commit is in the checkout.
const THEIRS_HERE: &str = "cat-file -e 5050505050505050^{commit}";
/// Whether the other PR's head is up to date with the base.
const THEIRS_CURRENT: &str = "merge-base --is-ancestor origin/main 5050505050505050";
/// #50 with its checks pending, as open_pending lists it.
const IN_FLIGHT: &str = "50 5050505050505050";
/// The commit message of a merge-up pushed for a near overlap.
const MARKED: &str = "Merge origin/main into pr-x\n\nLanding: agent-land";
/// A cancelled check (a newer run replaced it), as run_replaces reads a failed or cancelled check.
const SUPERSEDED: &str = r#"[{"name":"Checks","bucket":"cancel","workflow":"Checks","event":"pull_request","completedAt":"2026-11-27T18:00:00Z","link":"https://github.com/o/r/actions/runs/1/job/2"}]"#;
/// The newer run of its workflow, queued on the head.
const QUEUED_RUN: &str = r#"[{"databaseId":3,"status":"queued","conclusion":"","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-27T18:01:00Z","startedAt":""}]"#;

/// The index of the first logged line holding NEEDLE.
pub(super) fn at(s: &Script, needle: &str) -> usize {
    s.log()
        .iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no call holds {needle}"))
}

/// The index of the last logged line holding NEEDLE.
pub(super) fn last(s: &Script, needle: &str) -> usize {
    s.log()
        .iter()
        .rposition(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no call holds {needle}"))
}

/// The landing whole: the catch-up before the checks, then the checks and the base's move during them.
pub(super) fn land(l: &mut Land) -> Result<(), Stop> {
    l.catch_up_before()?;
    l.checks_caught_up()
}

/// The land-failed record's line.
pub(super) fn recorded(s: &Script) -> String {
    s.log()
        .into_iter()
        .find(|l| l.contains(LAND_FAILED))
        .expect("a land-failed record")
}

/// A head behind the base before the checks, whose own checks read LIVE (head_checks_live).
fn behind_before(s: &Script, live: &str) {
    s.on(AHEAD, 1, "", "");
    s.ok(LIVE, live);
}

/// A head behind by 2 whose own run is waited on before any merge-up: it lands behind, nothing merged or pushed, one
/// watch.
fn waited_on_then_lands_behind(s: &Script) {
    behind(s, &["2"]);
    green(s);
    repo(s);
    assert_eq!(land(&mut landing(s, LOOSE)), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH), s.count(WATCH)), (0, 0, 1));
}

#[test]
fn behind_before_the_checks_it_is_merged_up_and_pushed_then_the_checks_run_on_that_head() {
    let s = Script::new();
    behind(&s, &["2", "0"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 1));
    assert!(at(&s, PUSH) < at(&s, WATCH));
}

#[test]
fn a_merged_up_head_pre_push_refuses_stops_at_push_naming_the_failing_check_not_gits_last_line_ar_8482(
) {
    let s = Script::new();
    behind(&s, &["2"]);
    let out = "pre-push: cargo check\nerror[E0432]: unresolved import `crate::forge`\n --> src/lib.rs:3:5\nerror: failed to push some refs to 'git@github.com:o/r.git'\n";
    s.on(PUSH, 1, "", out);
    repo(&s);
    let end = landing(&s, LOOSE).catch_up_before();
    assert_eq!(
        end,
        Err(Stop::Fail(
            "push",
            "error[E0432]: unresolved import `crate::forge`".into()
        ))
    );
    assert_eq!(s.count(WATCH), 0);
}

#[test]
fn behind_before_the_checks_with_the_heads_run_pending_nothing_is_merged_and_the_green_head_lands_behind_a_clean_move_ar_7348(
) {
    let s = Script::new();
    behind_before(&s, "live");
    waited_on_then_lands_behind(&s);
}

#[test]
fn behind_before_the_checks_with_a_cancelled_check_whose_newer_run_is_queued_that_run_is_waited_on_nothing_pushed_ar_7348(
) {
    let s = Script::new();
    behind_before(&s, "stale");
    s.ok(STALE_READ, SUPERSEDED).ok(NEWER_RUNS, QUEUED_RUN);
    waited_on_then_lands_behind(&s);
}

#[test]
fn behind_before_the_checks_with_no_check_listed_but_a_run_open_on_the_head_it_is_waited_on_nothing_pushed_ar_7348(
) {
    let s = Script::new();
    behind_before(&s, "none");
    s.ok(OPEN_COUNT, "1");
    behind(&s, &["2"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH)), (0, 0));
}

/// Behind before the checks with failed or cancelled checks STALE over the head's runs RUNS: merged up before the
/// checks, as with no checks.
fn merged_up_before_over(stale: &str, runs: &str) {
    let s = Script::new();
    behind_before(&s, "stale");
    s.ok(STALE_READ, stale).ok(NEWER_RUNS, runs);
    behind(&s, &["2", "0"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert_eq!(s.count(PUSH), 1);
    assert!(at(&s, PUSH) < at(&s, WATCH));
}

#[test]
fn behind_before_the_checks_with_two_cancelled_checks_and_a_newer_run_for_only_one_it_is_merged_up_first_ar_7348(
) {
    let two = SUPERSEDED.replacen("}]", r#"},{"name":"gate guard","bucket":"cancel","workflow":"gate guard","event":"pull_request","completedAt":"2026-11-27T18:00:00Z","link":"https://github.com/o/r/actions/runs/1/job/3"}]"#, 1);
    merged_up_before_over(&two, QUEUED_RUN);
}

#[test]
fn behind_before_the_checks_with_a_cancelled_check_and_no_newer_run_of_its_workflow_it_is_merged_up_first_ar_7348(
) {
    merged_up_before_over(SUPERSEDED, "[]");
}

#[test]
fn behind_before_the_checks_with_a_failed_check_on_the_head_it_is_merged_up_first_as_with_no_checks_ar_5865(
) {
    merged_up_before_over(&SUPERSEDED.replace("cancel", "fail"), "[]");
}

#[test]
fn behind_before_the_checks_with_the_heads_run_live_it_is_waited_on_first_and_the_base_merged_up_only_after_it_ar_5865(
) {
    let s = Script::new();
    behind_before(&s, "live");
    own_lines_move(&s);
    behind(&s, &["2", "0"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert!(at(&s, LIVE) < at(&s, WATCH) && at(&s, WATCH) < at(&s, MERGE));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
    assert!(last(&s, PUSH) < last(&s, WATCH));
}

#[test]
fn a_merged_up_head_whose_run_is_live_is_its_own_re_check_so_the_green_head_lands_behind_the_moved_base_ar_5865(
) {
    let s = Script::new();
    behind_before(&s, "live");
    s.ok(MERGED_UP, "");
    s.ok("merge-base --is-ancestor HEAD^2 origin/main", "");
    behind(&s, &["3"]);
    green(&s);
    repo(&s);
    let mut l = landing(&s, LOOSE);
    assert_eq!(l.catch_up_before(), Ok(()));
    assert_eq!(l.before_waits, CATCHUP_WAITS);
    assert_eq!(l.checks_caught_up(), Ok(()));
    assert_eq!(s.count(MERGE), 0);
}

#[test]
fn behind_before_the_checks_with_the_heads_run_live_but_a_conflict_exits_3_before_any_wait_ar_5865()
{
    let s = Script::new();
    s.on(AHEAD, 1, "", "");
    s.on(TRIAL, 1, "", "");
    s.on(MERGE, 1, "", "CONFLICT (content): Merge conflict in f");
    s.ok(ABORT, "");
    behind(&s, &["2"]);
    repo(&s);
    assert_eq!(landing(&s, LOOSE).catch_up_before(), Err(Stop::Exit(3)));
    assert_eq!((s.count(LIVE), s.count(PUSH)), (0, 0));
    assert!(recorded(&s).contains("behind origin/main by 2 and merging it conflicts"));
}

/// ar-12396: the merge-up's conflict names the paths it left unmerged, read before the abort clears them.
#[test]
fn a_merge_up_that_conflicts_records_the_unmerged_paths() {
    let s = Script::new();
    s.on(MERGE, 1, "", "CONFLICT (content): Merge conflict in f");
    s.ok("diff --name-only --diff-filter=U", "f\ng/h.rs");
    s.ok(ABORT, "");
    behind(&s, &["2"]);
    repo(&s);
    assert_eq!(landing(&s, LOOSE).catch_up_before(), Err(Stop::Exit(3)));
    assert!(
        recorded(&s).contains("behind origin/main by 2 and merging it conflicts in f, g/h.rs --")
    );
    let log = s.log();
    let at = |n: &str| log.iter().position(|l| l.contains(n)).expect(n);
    assert!(at("--diff-filter=U") < at(ABORT));
}

#[test]
fn behind_before_the_checks_and_the_merge_conflicts_exits_3_aborted_with_nothing_pushed() {
    let s = Script::new();
    s.on(MERGE, 1, "", "CONFLICT (content): Merge conflict in f");
    s.ok(ABORT, "");
    behind(&s, &["2"]);
    repo(&s);
    assert_eq!(landing(&s, LOOSE).catch_up_before(), Err(Stop::Exit(3)));
    assert_eq!((s.count(ABORT), s.count(PUSH)), (1, 0));
}

#[test]
fn behind_after_a_green_gate_on_the_heads_own_lines_it_merges_follows_the_submodules_then_pushes_and_waits_on_that_head(
) {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "0"]);
    s.ok("rev-parse --show-toplevel", "/nowhere");
    s.ok(
        "-C /nowhere rev-parse -q --verify 0123456789abcdef^{commit}",
        "",
    );
    let raw =
        "-C /nowhere diff --raw -z --no-abbrev --no-renames --diff-filter=M 0123456789abcdef HEAD";
    s.ok(raw, "");
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert!(at(&s, MERGE) < at(&s, raw) && at(&s, raw) < at(&s, PUSH));
    // the pushed head is read for the mergeable wait, then its own checks
    assert_eq!(s.log()[at(&s, PUSH) + 1], "git rev-parse HEAD");
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
    assert!(last(&s, PUSH) < last(&s, WATCH));
}

#[test]
fn a_merged_up_head_whose_own_checks_go_red_stops_at_checks_dotfiles_1504() {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1"]);
    s.ok(WATCH, "").on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok(STALE_READ, "[]")
        .ok("--json name,bucket -q", r#"["Checks"]"#);
    green(&s);
    repo(&s);
    s.ok(NEWER_RUNS, "[]")
        .ok("statusCheckRollup", r#"{"statusCheckRollup":[]}"#)
        .ok("ci-lost-runner", "");
    assert_eq!(checks_failed(land(&mut landing(&s, LOOSE))), "Checks");
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
}

/// The base moves on during each checks run while POLICY makes it strict: merged up again each time, and the head
/// lands once the second merged-up head is green.
fn strict_merges_up_again(policy: &str) {
    let s = Script::new();
    behind(&s, &["0", "1", "1", "0"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, policy)), Ok(()));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (2, 3));
    // a strict base takes no file or hunk read: any move is merged up
    assert_eq!(s.count(HEAD_FILES), 0);
}

#[test]
fn the_base_moves_on_again_on_a_strict_base_protection_or_ruleset_it_merges_up_again_and_lands_once_green(
) {
    strict_merges_up_again(STRICT);
}

#[test]
fn the_base_moves_on_again_on_a_base_whose_protection_or_rules_cannot_be_read_counted_strict_it_merges_up_again(
) {
    strict_merges_up_again("queue unread");
    strict_merges_up_again("");
}

#[test]
fn the_base_moves_on_with_required_checks_that_are_not_strict_the_green_head_lands_behind_it() {
    let s = Script::new();
    behind(&s, &["0", "1"]);
    s.ok(
        LISTED,
        r#"[{"name":"Checks","bucket":"pass","workflow":"Checks"}]"#,
    );
    green(&s);
    repo(&s);
    let policy = "strict no\nrequired yes\nrequired_names [\"Checks\"]";
    assert_eq!(land(&mut landing(&s, policy)), Ok(()));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (0, 1));
}

#[test]
fn strictness_is_read_once_a_landing_however_many_catch_up_pushes_it_takes() {
    let s = Script::new();
    behind(&s, &["0", "1", "1", "0"]);
    s.ok("branch-policy", STRICT);
    green(&s);
    repo(&s);
    let mut l = landing(&s, "");
    l.policy = None;
    l.c.pr_ref = "o/r#42".into();
    assert_eq!(land(&mut l), Ok(()));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (2, 3));
    assert_eq!(s.count("branch-policy"), 1);
}

#[test]
fn a_pushed_catch_up_head_is_merged_only_once_the_forge_reads_that_head_with_a_known_mergeable() {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "0"]);
    s.ok(MERGEABLE, "fedcba9876543210 MERGEABLE")
        .ok(MERGEABLE, &format!("{HEAD} UNKNOWN"));
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert_eq!(s.count(MERGEABLE), 3);
    assert_eq!(s.sleeps().len(), 2);
    assert!(last(&s, MERGEABLE) < last(&s, WATCH));
}

#[test]
fn behind_after_a_green_gate_the_catch_up_pushes_to_the_prs_head_branch_whatever_the_local_branch_tracks(
) {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "0"]);
    s.ok("git push -q origin HEAD:refs/heads/feat/x", "");
    green(&s);
    repo(&s);
    let mut l = landing(&s, LOOSE);
    l.c.head_ref = "feat/x".into();
    assert_eq!(land(&mut l), Ok(()));
    let pushes: Vec<String> = s
        .log()
        .into_iter()
        .filter(|l| l.starts_with("git push"))
        .collect();
    assert_eq!(pushes, ["git push -q origin HEAD:refs/heads/feat/x"]);
}

#[test]
fn behind_after_a_green_gate_with_a_fork_head_it_stops_at_push_naming_the_push_to_run_nothing_merged(
) {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1"]);
    green(&s);
    repo(&s);
    let mut l = landing(&s, LOOSE);
    l.c.cross = true;
    match land(&mut l) {
        Err(Stop::Fail("push", why)) => assert!(why.contains("the PR head is on a fork"), "{why}"),
        other => panic!("not a stop at push: {other:?}"),
    }
    assert_eq!((s.count(MERGE), s.count("git push")), (0, 0));
}

#[test]
fn behind_after_a_green_gate_with_a_conflicting_merge_it_aborts_and_exits_3_nothing_pushed() {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1"]);
    s.on(MERGE, 1, "", "CONFLICT (content): Merge conflict in f");
    s.ok(ABORT, "");
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Err(Stop::Exit(3)));
    assert_eq!((s.count(ABORT), s.count(PUSH)), (1, 0));
    assert!(recorded(&s).contains("behind origin/main by 1 and merging it conflicts"));
}

/// A landing whose turn waits are read a 10-second poll apart.
fn turn_landing(s: &Script, policy: &str) -> Land {
    let mut l = landing(s, policy);
    l.k.poll = 10;
    l
}

#[test]
fn strict_base_another_pr_up_to_date_with_its_checks_pending_is_waited_for_then_the_head_merges_up_once_ar_7346(
) {
    let s = Script::new();
    // before: current; after: 1 behind; once #50 has landed, 2 behind; the merged-up head's run: current
    behind(&s, &["0", "1", "2", "0"]);
    s.ok(OPEN_PENDING, IN_FLIGHT).ok(OPEN_PENDING, "");
    s.ok(THEIRS_HERE, "").ok(THEIRS_CURRENT, "");
    green(&s);
    repo(&s);
    assert_eq!(land(&mut turn_landing(&s, STRICT)), Ok(()));
    assert_eq!(s.sleeps(), ["sleep 10"]);
    assert!(at(&s, "sleep 10") < at(&s, MERGE));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
}

#[test]
fn strict_base_the_pr_with_checks_pending_is_itself_behind_the_base_so_no_wait_merged_up_ar_7346() {
    let s = Script::new();
    behind(&s, &["0", "1", "0"]);
    s.ok(OPEN_PENDING, IN_FLIGHT);
    s.ok(THEIRS_HERE, "").on(THEIRS_CURRENT, 1, "", "");
    green(&s);
    repo(&s);
    assert_eq!(land(&mut turn_landing(&s, STRICT)), Ok(()));
    assert!(s.sleeps().is_empty());
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
}

/// open_pending answering LIST (rc RC): no turn waited for, and the head merged up once.
fn strict_no_wait(rc: i32, list: &str) {
    let s = Script::new();
    behind(&s, &["0", "1", "0"]);
    s.on(OPEN_PENDING, rc, list, if rc == 0 { "" } else { "ERR" });
    green(&s);
    repo(&s);
    assert_eq!(land(&mut turn_landing(&s, STRICT)), Ok(()));
    assert!(s.sleeps().is_empty());
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
}

#[test]
fn strict_base_with_no_landing_in_flight_waits_for_none_ar_7346_ar_9892() {
    // open_pending lists no row for this PR, a draft or an EXPECTED status (its own test:
    // land::checks a_pr_is_in_flight_on_an_open_check_run_a_pending_status_or_no_check_yet)
    strict_no_wait(0, "");
}

#[test]
fn the_read_of_the_open_prs_fails_no_wait_the_landing_goes_on_ar_7346() {
    strict_no_wait(1, "");
}

#[test]
fn no_strict_checks_an_overlap_merge_up_carries_the_landing_trailer_so_other_landers_yield_to_its_run_ar_7346(
) {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "0"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut landing(&s, LOOSE)), Ok(()));
    assert_eq!(s.count(MARKED_MERGE), 1);
    assert_eq!((s.count(PUSH), s.count(WATCH)), (1, 2));
}

/// #50 in flight, a merge-up when MARKED, changing THEIR files; the head changes fleet-dispatch and the base's move
/// README.md, so it lands behind the move once no turn holds it.
fn beside_in_flight(s: &Script, marked: bool, their: &str) {
    files(s, ".local/bin/fleet-dispatch", "README.md");
    s.ok(OPEN_PENDING, IN_FLIGHT).ok(OPEN_PENDING, "");
    s.ok(THEIRS_HERE, "");
    s.ok(
        "log -1 --format=%B 5050505050505050",
        if marked { MARKED } else { "their work" },
    );
    s.ok(THEIR_MB, "theirbase0000000").ok(THEIR_FILES, their);
}

/// The base moved by one during the checks and no turn is waited for: the green head lands with no sleep.
fn lands_with_no_turn(s: &Script) {
    behind(s, &["0", "1"]);
    green(s);
    repo(s);
    assert_eq!(land(&mut turn_landing(s, LOOSE)), Ok(()));
    assert!(s.sleeps().is_empty());
}

#[test]
fn no_strict_checks_a_marked_merge_up_sharing_a_file_in_its_run_is_waited_for_then_the_head_lands_behind_the_move_ar_7346(
) {
    let s = Script::new();
    beside_in_flight(&s, true, ".local/bin/fleet-dispatch\ndocs/y.md");
    behind(&s, &["0", "1", "2"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut turn_landing(&s, LOOSE)), Ok(()));
    assert_eq!(s.sleeps(), ["sleep 10"]);
    assert_eq!(
        (s.count("git merge -q"), s.count(PUSH), s.count(WATCH)),
        (0, 0, 1)
    );
}

#[test]
fn no_strict_checks_a_head_that_is_itself_a_marked_merge_up_lands_without_waiting_on_another_marked_run_3511_ar_7346(
) {
    let s = Script::new();
    s.ok("log -1 --format=%B HEAD", MARKED);
    beside_in_flight(&s, true, ".local/bin/fleet-dispatch");
    lands_with_no_turn(&s);
    assert_eq!(s.count(OPEN_PENDING), 0);
    assert_eq!((s.count(PUSH), s.count(WATCH)), (0, 1));
}

#[test]
fn no_strict_checks_a_run_in_flight_that_is_no_marked_merge_up_holds_no_turn_ar_7346() {
    let s = Script::new();
    beside_in_flight(&s, false, ".local/bin/fleet-dispatch");
    lands_with_no_turn(&s);
    assert_eq!((s.count(PUSH), s.count(WATCH)), (0, 1));
}

#[test]
fn no_strict_checks_a_marked_run_in_flight_sharing_no_file_with_the_head_holds_no_turn_ar_7346() {
    let s = Script::new();
    beside_in_flight(&s, true, ".local/bin/agent-land");
    lands_with_no_turn(&s);
    assert_eq!((s.count(PUSH), s.count(WATCH)), (0, 1));
}

fn ready_dir(tag: &str, ready: Option<&str>) -> String {
    let dir = std::env::temp_dir().join(format!("agent-land-ready-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(dir.join(".agent-land")).unwrap();
    if let Some(text) = ready {
        std::fs::write(dir.join(".agent-land/ready"), text).unwrap();
    }
    dir.to_string_lossy().into_owned()
}

#[test]
fn a_clone_whose_repo_declares_a_ready_command_runs_it_before_the_push_ar_13411() {
    let s = Script::new();
    s.ok("timeout 900 sh -ec pnpm install --frozen-lockfile", "");
    let dir = ready_dir("runs", Some("pnpm install --frozen-lockfile\n"));
    let mut l = landing(&s, LOOSE);
    l.c.clone = true;
    assert_eq!(l.ready_clone(&dir), Ok(()));
    assert_eq!(
        s.count("timeout 900 sh -ec pnpm install --frozen-lockfile"),
        1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_ready_command_stops_the_landing_at_push_naming_its_last_line_ar_13411() {
    let s = Script::new();
    s.on(
        "timeout 900 sh -ec pnpm install",
        1,
        "",
        "ERR_PNPM_NO_LOCKFILE\n",
    );
    let dir = ready_dir("fails", Some("pnpm install"));
    let mut l = landing(&s, LOOSE);
    l.c.clone = true;
    assert_eq!(
        l.ready_clone(&dir),
        Err(Stop::Fail(
            "push",
            "the clone's ready command `pnpm install` failed: ERR_PNPM_NO_LOCKFILE".into()
        ))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_ready_file_or_no_clone_runs_nothing_ar_13411() {
    let s = Script::new();
    let bare = ready_dir("bare", None);
    let mut l = landing(&s, LOOSE);
    l.c.clone = true;
    assert_eq!(l.ready_clone(&bare), Ok(()));
    let declared = ready_dir("own", Some("pnpm install"));
    l.c.clone = false;
    assert_eq!(l.ready_clone(&declared), Ok(()));
    assert_eq!(s.count("timeout 900 sh -ec"), 0);
    let _ = std::fs::remove_dir_all(&bare);
    let _ = std::fs::remove_dir_all(&declared);
}
