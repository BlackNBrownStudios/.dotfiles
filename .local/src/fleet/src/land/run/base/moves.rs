//! The base moving on during the checks on a base with no strict checks: a move far from the head's own lines lands
//! the green head behind it, one near them is merged up and re-checked, up to the overlap bound. These were
//! agent_land_head_catchup*.bats cases.

use super::super::checks::flow::{checks_failed, HEAD_RUNS, LISTED, OPEN_COUNT, WATCH};
use super::super::tests::green;
use super::super::Land;
use super::catchup::{
    behind, files, land, landing, own_lines_move, recorded, repo, LOOSE, MB, MERGE, PUSH, TRIAL,
};
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;

/// One file both sides change, with the head's hunks HEAD and the base's BASE (`git diff -U0` lines).
fn hunks(s: &Script, file: &str, head: &str, base: &str) {
    s.ok(&format!("-U0 --no-renames {MB} HEAD -- {file}"), head);
    s.ok(
        &format!("-U0 --no-renames {MB} origin/main -- {file}"),
        base,
    );
}

/// A landing with the default hunk margin of 5 lines.
fn near_by_5(s: &Script) -> Land {
    let mut l = landing(s, LOOSE);
    l.k.hunk_near = 5;
    l
}

/// The base moves on during the checks and the green head lands behind it, with nothing merged or pushed.
fn lands_behind(s: &Script) {
    behind(s, &["0", "1"]);
    green(s);
    repo(s);
    assert_eq!(land(&mut near_by_5(s)), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH), s.count(WATCH)), (0, 0, 1));
}

/// The base moves on during the checks and again on the merged-up head, near the head's lines each time: merged up
/// twice and landed once the third run is green.
fn merged_up_twice(s: &Script) {
    behind(s, &["0", "1", "3", "0"]);
    green(s);
    repo(s);
    assert_eq!(land(&mut near_by_5(s)), Ok(()));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (2, 3));
}

#[test]
fn no_strict_checks_and_the_base_moves_on_during_the_checks_the_green_head_lands_behind_it_ar_6934()
{
    let s = Script::new();
    lands_behind(&s);
}

#[test]
fn the_base_moves_on_by_files_the_head_does_not_change_the_green_head_lands_behind_it() {
    let s = Script::new();
    files(&s, ".local/bin/agent-land", "README.md");
    lands_behind(&s);
}

#[test]
fn the_base_moves_on_again_on_files_the_head_changes_merged_up_and_re_checked_naming_the_shared_files_2962_2963(
) {
    let s = Script::new();
    files(
        &s,
        ".local/bin/agent-land\ntests/unit/agent_land.bats\ndocs/x.md",
        ".local/bin/agent-land\ntests/unit/agent_land.bats\nREADME.md",
    );
    merged_up_twice(&s);
    assert!(
        s.log().iter().rposition(|l| l.contains(PUSH))
            < s.log().iter().rposition(|l| l.contains(WATCH))
    );
    let shared =
        "it changes files the head changes (.local/bin/agent-land, tests/unit/agent_land.bats)";
    assert_eq!(near_by_5(&s).base_touches_head().as_deref(), Some(shared));
}

#[test]
fn the_base_moves_on_on_a_file_the_head_changes_far_from_its_lines_the_green_head_lands_behind_it_ar_6682(
) {
    let s = Script::new();
    files(&s, ".local/bin/fleet-dispatch", ".local/bin/fleet-dispatch");
    hunks(
        &s,
        ".local/bin/fleet-dispatch",
        "@@ -120 +120 @@ fn\n@@ -300,0 +301,4 @@ fn",
        "@@ -7000,2 +7000,3 @@ fn",
    );
    lands_behind(&s);
}

#[test]
fn the_base_moves_on_again_within_hunk_near_lines_of_the_heads_own_merged_up_and_re_checked_ar_6682(
) {
    let s = Script::new();
    files(&s, ".local/bin/fleet-dispatch", ".local/bin/fleet-dispatch");
    hunks(
        &s,
        ".local/bin/fleet-dispatch",
        "@@ -120 +120 @@ fn\n@@ -170,0 +171,4 @@ fn",
        "@@ -165,2 +165,3 @@ fn",
    );
    merged_up_twice(&s);
}

/// What base_touches_head names for files HEAD and BASE with each file's hunks (file, head's, base's).
fn touches(head: &str, base: &str, each: &[(&str, &str, &str)]) -> Option<String> {
    let s = Script::new();
    files(&s, head, base);
    for (f, h, b) in each {
        hunks(&s, f, h, b);
    }
    repo(&s);
    near_by_5(&s).base_touches_head()
}

#[test]
fn of_two_shared_files_one_near_and_one_far_only_the_near_one_is_named_ar_6682() {
    let both = ".local/bin/fleet-dispatch\n.local/bin/agent-queue";
    let each = [
        (
            ".local/bin/fleet-dispatch",
            "@@ -100 +100 @@",
            "@@ -7000 +7000 @@",
        ),
        (
            ".local/bin/agent-queue",
            "@@ -97,0 +98,3 @@",
            "@@ -100 +100 @@",
        ),
    ];
    let named = "it changes files the head changes (.local/bin/agent-queue)";
    assert_eq!(touches(both, both, &each).as_deref(), Some(named));
}

#[test]
fn hunks_exactly_hunk_near_lines_apart_are_near_and_one_more_line_is_far_ar_6682() {
    let f = ".local/bin/fleet-dispatch";
    assert!(touches(f, f, &[(f, "@@ -100 +100 @@", "@@ -105 +105 @@")]).is_some());
    assert_eq!(
        touches(f, f, &[(f, "@@ -100 +100 @@", "@@ -106 +106 @@")]),
        None
    );
}

#[test]
fn a_shared_file_with_no_readable_hunk_a_binary_or_a_failed_diff_is_near_ar_6682() {
    let f = "assets/logo.png";
    let named = "it changes files the head changes (assets/logo.png)";
    assert_eq!(touches(f, f, &[]).as_deref(), Some(named));
}

#[test]
fn the_base_moves_on_again_on_the_heads_files_and_the_re_checked_head_goes_red_it_stops_at_checks()
{
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "3"]);
    s.ok(WATCH, "")
        .ok(WATCH, "")
        .on(WATCH, 1, "Checks\tfail\t1m\n", "");
    s.ok("completedAt,link", "[]")
        .ok("--json name,bucket -q", r#"["Checks"]"#);
    s.ok("event,createdAt,startedAt", "[]")
        .ok("statusCheckRollup", r#"{"statusCheckRollup":[]}"#);
    s.ok("ci-lost-runner", "");
    green(&s);
    repo(&s);
    assert_eq!(checks_failed(land(&mut near_by_5(&s))), "Checks");
    assert_eq!((s.count(PUSH), s.count(WATCH)), (2, 3));
}

#[test]
fn the_base_keeps_changing_the_heads_files_past_catchup_overlap_waits_runs_it_exits_3_never_behind_it(
) {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1", "3", "3", "3"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut near_by_5(&s)), Err(Stop::Exit(3)));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (3, 4));
    let cause = "behind origin/main by 3 after 3 checks runs, and it changes files the head changes (.local/bin/agent-land)";
    assert!(recorded(&s).contains(cause), "{}", recorded(&s));
}

#[test]
fn a_pushed_head_that_reports_no_checks_after_the_gates_head_ran_green_stops_at_checks() {
    let s = Script::new();
    own_lines_move(&s);
    behind(&s, &["0", "1"]);
    s.ok(WATCH, "")
        .on(WATCH, 1, "no checks reported on the 'x' branch\n", "");
    // the first watch's green reads, with no further green watch after it
    s.ok(OPEN_COUNT, "0").ok(LISTED, "[]").ok(HEAD_RUNS, "[]");
    // a tree with no workflow takes no outage wait (outage_wait)
    s.ok("git ls-tree", "");
    repo(&s);
    let mut l = near_by_5(&s);
    l.k.tries = 2;
    let why = checks_failed(land(&mut l));
    assert!(why.contains("though the gate's head ran green"), "{why}");
}

#[test]
fn the_base_moves_on_again_into_a_conflict_the_merge_up_conflicts_and_exits_3() {
    let s = Script::new();
    behind(&s, &["0", "1"]);
    s.on(TRIAL, 1, "", "");
    s.on(MERGE, 1, "", "CONFLICT (content): Merge conflict in f");
    s.ok("git merge --abort", "");
    green(&s);
    repo(&s);
    assert_eq!(land(&mut near_by_5(&s)), Err(Stop::Exit(3)));
    assert_eq!((s.count(PUSH), s.count(WATCH)), (0, 1));
}

#[test]
fn merged_up_before_the_checks_then_the_base_moves_on_no_merge_up_after_them_the_green_head_lands_behind_it_ar_6934(
) {
    let s = Script::new();
    behind(&s, &["2", "1"]);
    green(&s);
    repo(&s);
    assert_eq!(land(&mut near_by_5(&s)), Ok(()));
    assert_eq!((s.count(MERGE), s.count(PUSH), s.count(WATCH)), (1, 1, 1));
}
