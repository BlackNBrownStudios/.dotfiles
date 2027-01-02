//! The record of a merged PR on its item: the merge proof, the PR and merge commit on the item, the move to done, the
//! files that credit it, the queue's lock retried, a --partial landing's open_pr: hand-back, and which landings claim the
//! item for their session. These were agent_land_item.bats cases, which ran the agent-land binary over gh, git
//! and notes stubs and the real agent-queue; here finish and its steps run over a held script, and each case asserts
//! the queue writes, as the bats one read their result back with agent-queue show.

use super::super::args::Args;
use super::super::tests::{checkout, failed, refused, scripted};
use super::super::Land;
use crate::land::gate::Stop;
use fleet_base::json;
use fleet_base::test_util::calls::Script;

const MERGE: &str = "fedcba9876543210fedcba9876543210fedcba98";
const LOCKED: &str = "agent-queue: the queue is locked by another writer";
const REFUSING: &str =
    "merge_proof: REFUSING: evidence commit fedcba98 is not an ancestor of origin/main";

/// A landing of o/r#42 on ITEM, which the PR merged, whose record is IT (JSON). Three tries of a busy lock, as
/// AGENT_LAND_QUEUE_TRIES=3.
fn merged(s: &Script, item: &str, it: &str) -> Land {
    let mut l = scripted(s, "");
    l.c.item = item.into();
    l.c.pr_ref = "o/r#42".into();
    l.c.it = json::parse(it).unwrap();
    l.c.tries = 3;
    l
}

/// The same landing with --partial.
fn partial(s: &Script, item: &str, it: &str) -> Land {
    let mut l = merged(s, item, it);
    l.c.partial = true;
    l
}

/// What finish calls around the item, answered as the bats stubs did, and no session around it: a test adds its own
/// rules and variables first, so they answer before these.
fn around(s: &Script, item: &str, it: &str) {
    for k in ["CLAUDE_CODE_SESSION_ID", "AGENT_QUEUE_ITEM", "TMUX"] {
        s.env(k, "");
    }
    s.ok("-- body .body", "The change.\n\nItem: x\n")
        .ok("comms-lint", "")
        .ok("-- mergeCommit", MERGE)
        .ok(
            "merge-proof",
            "evidence commit fedcba98 is an ancestor of origin/main",
        )
        .ok("dotfiles-autopull", "")
        .ok("schedules-sync", "")
        .ok("retire --origin agent-land", "")
        .ok("mirror-sync", "")
        .ok("notes ingest", "")
        .on(
            "git show origin/main:.agent-land/",
            128,
            "",
            "fatal: path does not exist",
        )
        .ok(&format!("agent-queue show {item} --json"), it)
        .ok("agent-queue claim", "")
        .ok("agent-queue set", "")
        .ok("agent-core forge gh-files", "")
        .ok("agent-queue attribute", "")
        .ok("agent-queue store watch-gate", "")
        .ok("agent-queue move", "")
        .ok("gh repo view o/r ", "o/r\n");
}

/// The `agent-queue set <item> pr=...` call that records the merge.
fn recorded(s: &Script, item: &str) -> String {
    let set = format!("agent-queue set {item} pr=");
    let all: Vec<String> = s
        .log()
        .into_iter()
        .filter(|l| l.starts_with(&set))
        .collect();
    assert_eq!(all.len(), 1, "{all:?}");
    all[0].clone()
}

/// The `--why` a failed step records (`notes ingest record --action land-failed`).
fn why_recorded(s: &Script) -> String {
    let all: Vec<String> = s
        .log()
        .into_iter()
        .filter(|l| l.contains("--action land-failed"))
        .collect();
    assert_eq!(all.len(), 1, "{all:?}");
    let why = all[0].split_once(" --why ").map_or("", |(_, w)| w);
    // What follows ` -- ` is the event's title, the PR here.
    why.rsplit_once(" -- ").map_or(why, |(w, _)| w).to_string()
}

#[test]
fn a_partial_landing_whose_proof_fails_after_the_merge_keeps_the_partial_marker_ar_2904() {
    let s = checkout();
    s.on("merge-proof", 1, "", REFUSING);
    around(&s, "ship", "{}");
    let mut l = partial(&s, "ship", "{}");
    assert_eq!(l.mark_partial(), Ok(()));
    assert_eq!(failed(l.finish()), ("proof", REFUSING.into()));
    // Negative control: the marker was set, and nothing after the proof wrote the item again.
    assert_eq!(s.count("agent-queue set ship partial=yes"), 1);
    assert_eq!(s.count("agent-queue set"), 1);
}

#[test]
fn a_merge_commit_not_on_origin_base_is_refused_the_item_stays_open_and_no_row_closes() {
    let s = checkout();
    s.on("merge-proof", 1, "", REFUSING);
    around(&s, "fix", r#"{"row":"game:fix it"}"#);
    let mut l = merged(&s, "fix", r#"{"row":"game:fix it"}"#);
    let stop = l.finish().unwrap_err();
    assert_eq!(l.c.stopped(stop), 1);
    assert_eq!(why_recorded(&s), format!("merged, but proof: {REFUSING}"));
    assert_eq!(s.count("notes ptask"), 0);
    assert_eq!(s.count("agent-queue set"), 0);
    assert_eq!(s.count("agent-queue move"), 0);
    // NEGATIVE CONTROL: the same merge proven on the base closes the row, with the PR and the commit as its proof
    let s = checkout();
    s.ok("agent-queue owner-check", "").ok("notes ", "");
    around(&s, "fix", r#"{"row":"game:fix it"}"#);
    let mut l = merged(&s, "fix", r#"{"row":"game:fix it"}"#);
    assert_eq!(l.finish(), Ok(()));
    let proof = format!("--proof pr:o/r#42 commit:{}", &MERGE[..12]);
    let closed = format!("notes ptask game --owner agent done fix it {proof}");
    assert_eq!(s.count(&closed), 1, "{:?}", s.log());
}

#[test]
fn the_item_records_the_proven_merge_commit() {
    let s = checkout();
    around(&s, "ship", "{}");
    s.env("CLAUDE_CODE_SESSION_ID", "sid-m");
    let mut l = merged(&s, "ship", "{}");
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(
        recorded(&s, "ship"),
        format!("agent-queue set ship pr=o/r#42 merged={MERGE} partial= open_pr= closing_pr=o/r#42 landed_by=sid-m=o/r#42")
    );
    assert_eq!(s.count("agent-queue claim ship"), 1);
    assert_eq!(s.count("agent-queue move ship done --status ok"), 1);
}

#[test]
fn no_queue_item_is_refused_before_any_gh_or_git_call_naming_how_to_add_one() {
    let s = checkout();
    s.env("AGENT_QUEUE_ITEM", "").ok("agent-queue mine", "");
    let mut l = scripted(&s, "");
    let why = refused(l.find_item(""));
    assert!(
        why.starts_with("no queue item for this session: agent-queue add --running"),
        "{why}"
    );
    assert_eq!(s.log(), ["agent-queue mine"]);
}

#[test]
fn project_title_and_sheet_are_gone_the_item_is_the_record() {
    // A held script with no rule: any call would fail the test.
    let s = checkout();
    let read = |w: &[&str]| refused(Args::read(&mut fleet_base::call::strs(w)));
    let why = read(&["42", "--project", "dotfiles", "--title", "ship it"]);
    assert!(why.starts_with("--project is gone"), "{why}");
    assert_eq!(
        read(&["42", "--item", "ship", "--sheet"]),
        "unknown flag: --sheet"
    );
    assert!(s.log().is_empty());
}

#[test]
fn the_prs_changed_files_credit_the_item_through_agent_queue_attribute() {
    // Which project owns the most of them is agent-queue attribute's (queue/setverbs.rs); the landing hands it the
    // list and says its answer. A diff too big for GitHub to list is read from git inside agent-core forge gh-files
    // (forge_pr gh-files, fleet_dispatch_adopt.bats), so the landing makes the same one call for it.
    let s = checkout();
    s.ok(
        "agent-core forge gh-files o/r 42 . origin",
        "Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs\nAssets/Shared/S.cs\n",
    )
    .ok(
        "agent-queue attribute played",
        "credited to arena (touches arena level)\n",
    );
    let l = merged(&s, "played", "{}");
    assert_eq!(l.credit(), ", credited to arena (touches arena level)");
    assert_eq!(
        s.log(),
        [
            "agent-core forge gh-files o/r 42 . origin",
            "agent-queue attribute played"
        ]
    );
}

#[test]
fn files_that_cannot_be_read_leave_the_items_project_and_never_fail_the_landing() {
    let s = checkout();
    s.on("agent-core forge gh-files o/r", 1, "", "gh: HTTP 502");
    around(&s, "unread", "{}");
    let mut l = merged(&s, "unread", "{}");
    assert_eq!(l.credit(), ", not credited (gh api: gh: HTTP 502)");
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue attribute"), 0);
    assert_eq!(s.count("agent-queue move unread done --status ok"), 1);
}

#[test]
fn a_file_list_past_a_pipes_buffer_that_attribute_leaves_unread_credits_nothing_and_is_no_failure_6372(
) {
    // The list goes to attribute as a scratch file (kept.rs), never a pipe, so a reader that exits unread is no
    // SIGPIPE: its exit 0 with no word is no credit and no "not credited ()".
    let s = checkout();
    let files: String = (1..=5000)
        .map(|n| format!("docs/wide/file-{n:05}.md\n"))
        .collect();
    s.ok("agent-core forge gh-files", &files)
        .ok("agent-queue attribute wide", "");
    assert_eq!(merged(&s, "wide", "{}").credit(), "");
}

#[test]
fn an_attribute_that_fails_with_no_output_names_its_exit_code_and_the_landing_still_lands_ar_10711()
{
    let s = checkout();
    s.on("agent-queue attribute mute", 3, "", "")
        .ok("agent-core forge gh-files o/r", "README.md\n");
    around(&s, "mute", "{}");
    let mut l = merged(&s, "mute", "{}");
    assert_eq!(
        l.credit(),
        ", not credited (agent-queue attribute exited 3 with no output)"
    );
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue move mute done --status ok"), 1);
}

#[test]
fn a_lock_timeout_on_the_item_step_is_retried_and_the_item_still_gets_the_pr_and_moves_to_done() {
    let s = checkout();
    let set = "agent-queue set tidy-loader pr=";
    s.on(set, fleet_base::EX_TEMPFAIL, "", LOCKED)
        .on(set, fleet_base::EX_TEMPFAIL, "", LOCKED)
        .ok(set, "");
    around(&s, "tidy-loader", "{}");
    let mut l = merged(&s, "tidy-loader", "{}");
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count(&format!("{set}o/r#42 ")), 3);
    assert_eq!(s.count("agent-queue move tidy-loader done --status ok"), 1);
}

#[test]
fn a_lock_that_stays_busy_past_every_try_fails_the_item_step_naming_the_lock() {
    let s = checkout();
    s.on(
        "agent-queue set tidy-loader pr=",
        fleet_base::EX_TEMPFAIL,
        "",
        LOCKED,
    );
    around(&s, "tidy-loader", "{}");
    let mut l = merged(&s, "tidy-loader", "{}");
    assert_eq!(failed(l.finish()), ("item", LOCKED.into()));
    assert_eq!(s.count("agent-queue set tidy-loader pr="), 3);
    assert_eq!(s.count("agent-queue move"), 0);
}

#[test]
fn a_warning_agent_queue_show_prints_on_stderr_stays_out_of_the_item_json() {
    let s = checkout();
    let it = r#"{"slug":"tidy-loader","state":"running"}"#;
    s.on(
        "show tidy-loader --json",
        0,
        it,
        "agent-queue: tidy-loader: a phase line it was filed for is gone from plan.md",
    );
    around(&s, "tidy-loader", it);
    let mut l = merged(&s, "tidy-loader", it);
    assert_eq!(l.read_item(), Ok(json::parse(it).unwrap()));
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue move tidy-loader done --status ok"), 1);
}

#[test]
fn a_warning_the_move_to_done_prints_leaves_the_landing_closing_the_item_ar_10954() {
    // The warning is said on stderr (record_merge), which a test cannot read; the move's exit 0 is the close.
    let s = checkout();
    s.on(
        "agent-queue move tidy-loader done",
        0,
        "",
        "agent-queue: tidy-loader: proves_at not set",
    );
    around(&s, "tidy-loader", "{}");
    let mut l = merged(&s, "tidy-loader", "{}");
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue move tidy-loader done --status ok"), 1);
}

#[test]
fn a_busy_lock_on_the_move_to_done_after_the_merge_names_the_re_run_which_closes_the_item_ar_3089()
{
    let s = checkout();
    let mv = "agent-queue move tidy-loader done --status ok";
    for _ in 0..3 {
        s.on(mv, fleet_base::EX_TEMPFAIL, "", LOCKED);
    }
    s.ok(mv, "");
    around(&s, "tidy-loader", "{}");
    let mut l = merged(&s, "tidy-loader", "{}");
    l.c.landed = true;
    let stop = l.finish().unwrap_err();
    assert_eq!(l.c.stopped(stop), 1);
    let rerun = "; #42 is merged and only its record is left: re-run agent-land 42 --item tidy-loader to finish it";
    assert_eq!(
        why_recorded(&s),
        format!("merged, but item: {LOCKED}{rerun}")
    );
    assert!(recorded(&s, "tidy-loader").contains(" closing_pr=o/r#42"));
    assert_eq!(s.count(mv), 3);
    // The re-run: the lock is free, so the move goes through.
    let mut again = merged(&s, "tidy-loader", "{}");
    assert_eq!(again.finish(), Ok(()));
    assert_eq!(s.count(mv), 4);
}

#[test]
fn a_failure_before_the_merge_names_no_re_run_of_a_merged_pr_negative_control() {
    let s = checkout();
    s.ok("notes ingest", "");
    let l = merged(&s, "ship", "{}");
    assert_eq!(l.c.stopped(Stop::Fail("checks", "Checks failed".into())), 1);
    assert_eq!(why_recorded(&s), "checks: Checks failed");
}

#[test]
fn a_lock_timeout_on_the_pre_merge_item_read_is_retried() {
    let s = checkout();
    let show = "agent-queue show tidy-loader --json";
    s.on(show, fleet_base::EX_TEMPFAIL, "", LOCKED)
        .on(show, fleet_base::EX_TEMPFAIL, "", LOCKED)
        .ok(show, "{}");
    let l = merged(&s, "tidy-loader", "{}");
    assert_eq!(l.read_item(), Ok(json::parse("{}").unwrap()));
    assert_eq!(s.count(show), 3);
}

#[test]
fn a_pre_merge_item_read_whose_lock_never_clears_says_so_and_nothing_merges() {
    let s = checkout();
    s.env("AGENT_QUEUE_ITEM", "").on(
        "agent-queue show second --json",
        fleet_base::EX_TEMPFAIL,
        "",
        LOCKED,
    );
    let mut l = merged(&s, "", "{}");
    assert_eq!(
        refused(l.find_item("second")),
        "the queue is locked by another writer: nothing merged, re-run"
    );
    // find_item is setup's first step: nothing but the reads ran, so no merge.
    assert_eq!(s.log(), ["agent-queue show second --json"; 3]);
}

#[test]
fn agent_land_gates_nothing_on_after_and_a_landing_clears_open_pr_ar_10427() {
    let s = checkout();
    let it = r#"{"after":"base"}"#;
    around(&s, "tidy-loader", it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-l");
    let mut l = merged(&s, "tidy-loader", it);
    assert_eq!(l.finish(), Ok(()));
    assert!(recorded(&s, "tidy-loader").contains(" open_pr= closing_pr=o/r#42 "));
    assert_eq!(s.count("agent-queue move tidy-loader done --status ok"), 1);
}

#[test]
fn a_partial_landing_takes_only_its_own_pr_out_of_open_pr_ar_3852_ar_9167() {
    // open_pr=-<ref> is the store's edit under its lock: the item's other open PR (o/r#9) stays, and one naming only
    // this PR is cleared, so the item never parks on a merged PR.
    for open in ["o/r#9", "o/r#42"] {
        let s = checkout();
        // o/r#9 is open on its forge, so it stays.
        s.ok("agent-core forge dir o/r#9", ".\n")
            .ok("agent-core forge view o/r#9", "OPEN\n");
        let it = format!(r#"{{"open_pr":"{open}"}}"#);
        around(&s, "tidy-loader", &it);
        let mut l = partial(&s, "tidy-loader", &it);
        assert_eq!(l.finish(), Ok(()));
        assert_eq!(
            recorded(&s, "tidy-loader"),
            format!(
                "agent-queue set tidy-loader pr=o/r#42 merged={MERGE} partial=yes open_pr=-o/r#42"
            )
        );
        assert_eq!(
            s.count("agent-queue move"),
            0,
            "a partial leaves it running"
        );
    }
}

#[test]
fn a_partial_landing_on_an_item_another_session_owns_records_the_pr_without_claiming_it_ar_3368() {
    let s = checkout();
    let it = r#"{"sessions":"sid-owner"}"#;
    around(&s, "ship", it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-lander");
    let mut l = partial(&s, "ship", it);
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue claim"), 0);
    assert!(
        recorded(&s, "ship").ends_with(" partial=yes open_pr=-o/r#42 landed_by=sid-lander=o/r#42")
    );

    // The final landing, #43 in o/p, from the same non-worker session leaves sessions: alone too (ar-8585), and
    // landed_by names both (ar-2779).
    let prior = "abcdef0123456789abcdef0123456789abcdef01";
    let it = format!(
        r#"{{"sessions":"sid-owner","pr":"o/r#42","merged":"{prior}","partial":"yes","landed_by":"sid-lander=o/r#42"}}"#
    );
    let s = checkout();
    around(&s, "ship", &it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-lander");
    let mut l = merged(&s, "ship", &it);
    (l.c.pr, l.c.pr_ref) = ("43".into(), "o/p#43".into());
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue claim"), 0);
    assert_eq!(
        recorded(&s, "ship"),
        format!("agent-queue set ship pr=o/r#42 o/p#43 merged={prior} {MERGE} partial= open_pr= closing_pr=o/p#43 landed_by=sid-lander=o/r#42 sid-lander=o/p#43")
    );
    assert_eq!(s.count("agent-queue move ship done --status ok"), 1);
}

#[test]
fn a_hand_land_from_a_non_worker_session_leaves_the_items_sessions_unchanged_ar_8585() {
    let s = checkout();
    let it = r#"{"sessions":"sid-worker"}"#;
    around(&s, "handed", it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-coord");
    let mut l = merged(&s, "handed", it);
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue claim"), 0);
    assert!(recorded(&s, "handed").ends_with(" landed_by=sid-coord=o/r#42"));

    // Negative control: the item's own worker (AGENT_QUEUE_ITEM names it) is recorded.
    let s = checkout();
    let it = r#"{"sessions":"sid-old"}"#;
    around(&s, "mine", it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-new")
        .env("AGENT_QUEUE_ITEM", "mine");
    let mut l = merged(&s, "mine", it);
    assert_eq!(l.finish(), Ok(()));
    assert_eq!(s.count("agent-queue claim mine"), 1);
}

/// A --partial landing from session sid-new, in tmux session dotfiles-agent-9 of server `default` when TMUX is set,
/// on an item whose `session:` is SESSION: whether it claimed the item.
fn claims(session: &str, tmux: &str) -> bool {
    let s = checkout();
    let it = format!(r#"{{"session":"{session}","sessions":"sid-old"}}"#);
    s.ok(
        "tmux display-message -p #{session_name}",
        "dotfiles-agent-9\n",
    );
    around(&s, "resumed", &it);
    s.env("CLAUDE_CODE_SESSION_ID", "sid-new").env("TMUX", tmux);
    let mut l = partial(&s, "resumed", &it);
    assert_eq!(l.finish(), Ok(()));
    s.count("agent-queue claim resumed") == 1
}

#[test]
fn a_partial_landing_claims_an_item_by_its_tmux_session_or_with_no_tmux_to_compare_ar_3368() {
    let tmux = "/tmp/tmux-1000/default,123,0";
    assert!(
        !claims("lab:foreign-sess", tmux),
        "another tmux session owns it"
    );
    assert!(
        claims("default:dotfiles-agent-9", tmux),
        "its own, under a new id"
    );
    assert!(claims("lab:somewhere", ""), "no tmux to compare");
}
