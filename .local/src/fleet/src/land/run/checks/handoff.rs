//! The checks wait's hand-off (ar-6496): a dispatched session whose wait passes HANDOFF_AFTER hands its item off
//! awaiting the PR and exits 6, leaving a note with the command that lands it again. These were agent_land_checks.bats
//! cases, which ran the agent-land binary with an agent-queue stub on PATH.

use super::super::args::Args;
use super::super::handoff::HANDED_OFF;
use super::super::tests::scripted;
use super::super::Land;
use super::flow::{checks_failed, HEAD_RUNS, ROLLUP, WATCH};
use crate::land::checks::TIMED_OUT;
use crate::land::gate::Stop;
use crate::test_util::calls::Script;
use crate::test_util::{write, Scratch};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The queue's hand-off verb.
const HANDOFF: &str = "agent-queue handoff";
/// The read of the checkout's top, where the note looks for the repo's own landing wrapper.
const TOP: &str = "git rev-parse --show-toplevel";
const WRAPPER: &str = "scripts/test/gate-and-land.sh";
const PENDING: &str = r#"{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"IN_PROGRESS","conclusion":null,"detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}"#;
const GREEN: &str = r#"{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}"#;
const HANDED: &str = "ship: handed off (1 of 2) to wait on o/r#42 in review\n";
const REFUSED: &str =
    "agent-queue: ship has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session\n";

/// A script whose watch times out on a check still pending, in a session whose own item is SESSION, with the
/// handoffs store under STORE and the checkout's top at TOP_DIR.
fn pending(s: &Script, store: &Path, session: &str, top_dir: &Path) {
    s.on(WATCH, TIMED_OUT, "", "")
        .ok(ROLLUP, PENDING)
        .ok(HEAD_RUNS, "[]");
    s.ok(TOP, &top_dir.display().to_string());
    s.env("AGENT_STORE_DIR", &store.display().to_string())
        .env("AGENT_QUEUE_ITEM", session);
}

/// Item ship's landing of o/r#42 as ARGV ran it, HANDOFF_AFTER 1, that has already waited WAITED seconds.
fn landing(argv: &[&str], waited: u64) -> Land {
    let mut argv = crate::call::strs(argv);
    let a = Args::read(&mut argv).ok().unwrap();
    let mut l = scripted("");
    l.argv = argv;
    (l.c.item, l.c.plan, l.c.phase) = (a.item, a.plan, a.phase);
    l.c.pr_ref = "o/r#42".into();
    l.c.method = if a.merge_commit {
        "--merge"
    } else {
        "--squash"
    }
    .into();
    l.k.handoff_after = 1;
    l.t0 = Instant::now()
        .checked_sub(Duration::from_secs(waited))
        .unwrap();
    l
}

/// The note a hand-off of o/r#42 leaves for item ship.
fn note(store: &Path) -> String {
    std::fs::read_to_string(store.join("handoffs/ship-land-o-r-42.md")).unwrap()
}

/// A checkout top with the repo's landing wrapper in it.
fn wrapped() -> Scratch {
    let top = Scratch::new("handoff-top");
    write(&top.0.join(WRAPPER), "");
    top
}

/// Land ARGV in a dispatched session past HANDOFF_AFTER on a checkout whose top is TOP: it hands off, and the note.
fn handed_off(argv: &[&str], top: &Path) -> String {
    let (s, store) = (Script::new(), Scratch::new("handoff-store"));
    pending(&s, &store.0, "ship", top);
    s.ok(HANDOFF, HANDED);
    assert_eq!(landing(argv, 60).wait_checks(), Err(Stop::Exit(HANDED_OFF)));
    note(&store.0)
}

#[test]
fn a_dispatched_session_whose_checks_wait_passes_handoff_after_hands_its_item_off_awaiting_the_pr_and_exits_6_ar_6496(
) {
    let (s, store, top) = (
        Script::new(),
        Scratch::new("handoff-store"),
        Scratch::new("handoff-top"),
    );
    pending(&s, &store.0, "ship", &top.0);
    s.ok(HANDOFF, HANDED);
    let argv = [
        "42",
        "--item",
        "ship",
        "--plan",
        "/plans/p.md",
        "--phase",
        "the phase",
    ];
    assert_eq!(
        landing(&argv, 60).wait_checks(),
        Err(Stop::Exit(HANDED_OFF))
    );
    // asked once, before any read of the checks, with the PR to await and the note to land it from
    let calls = s.log();
    let asked: Vec<&String> = calls.iter().filter(|c| c.contains(HANDOFF)).collect();
    assert_eq!(asked.len(), 1);
    let path = store.0.join("handoffs/ship-land-o-r-42.md");
    assert!(
        asked[0].starts_with(&format!(
            "{HANDOFF} ship --note {} --await o/r#42 --dir ",
            path.display()
        )),
        "{}",
        asked[0]
    );
    assert_eq!(s.count(WATCH), 0);
    let n = note(&store.0);
    assert!(
        n.contains(r"    agent-land 42 --item ship --plan /plans/p.md --phase the\ phase"),
        "{n}"
    );
    assert!(n.starts_with("# ship: landing #42 (o/r#42) handed off while waiting on its checks"));
}

/// ar-10329: the landing may leave its cwd for the PR's checkout, so the note's re-run names the plan absolutely.
#[test]
fn a_handoff_note_names_a_relative_plan_by_its_absolute_path_ar_10329() {
    let top = Scratch::new("handoff-top");
    let n = handed_off(
        &[
            "42",
            "--item",
            "ship",
            "--plan",
            "p.md",
            "--phase",
            "the phase",
        ],
        &top.0,
    );
    // made absolute lexically from the cwd, as realpath -m does
    let abs: PathBuf = std::env::current_dir().unwrap().join("p.md");
    assert!(
        n.contains(&format!(
            r"agent-land 42 --item ship --plan {} --phase the\ phase",
            abs.display()
        )),
        "{n}"
    );
}

/// ar-8795: a bare agent-land never takes the landing-queue seat a repo's wrapper takes.
#[test]
fn the_handoff_note_of_a_repo_with_a_landing_wrapper_names_it_with_only_the_flags_it_takes_ar_8795()
{
    let top = wrapped();
    let n = handed_off(
        &[
            "42",
            "--item",
            "ship",
            "--plan",
            "/plans/p.md",
            "--phase",
            "the phase",
        ],
        &top.0,
    );
    let want = format!(
        r"{}/{WRAPPER} --title <the PR title, used only if no PR is open> --item ship --plan /plans/p.md --phase the\ phase",
        top.0.display()
    );
    assert!(n.contains(&want), "{n}");
    assert!(!n.contains("agent-land 42"), "{n}");
}

#[test]
fn a_merge_commit_landing_the_wrapper_cannot_express_keeps_the_bare_agent_land_argv_ar_8795() {
    let top = wrapped();
    let n = handed_off(&["42", "--item", "ship", "--merge-commit"], &top.0);
    assert!(
        n.contains("    agent-land 42 --item ship --merge-commit\n"),
        "{n}"
    );
    assert!(!n.contains("gate-and-land"), "{n}");
}

#[test]
fn negative_control_the_handoff_note_of_a_repo_with_no_landing_wrapper_keeps_the_bare_agent_land_argv_ar_8795(
) {
    let top = Scratch::new("handoff-top");
    let n = handed_off(
        &[
            "42",
            "--item",
            "ship",
            "--plan",
            "/plans/p.md",
            "--phase",
            "the phase",
        ],
        &top.0,
    );
    assert!(
        n.contains("    agent-land 42 --item ship --plan /plans/p.md"),
        "{n}"
    );
    assert!(!n.contains("gate-and-land"), "{n}");
}

/// A landing of item ship in a session whose own item is SESSION, HANDOFF_AFTER AFTER, waited WAITED, and a wait bound
/// of 0: whether it hands off first, or the wait runs to its own bound with no hand-off asked.
fn ends_at_its_bound(session: &str, after: u64, waited: u64) {
    let (s, store, top) = (
        Script::new(),
        Scratch::new("handoff-store"),
        Scratch::new("handoff-top"),
    );
    pending(&s, &store.0, session, &top.0);
    let mut l = landing(&["42", "--item", "ship"], waited);
    (l.k.handoff_after, l.k.wait_timeout) = (after, 0);
    assert_eq!(
        checks_failed(l.wait_checks()),
        "timed out waiting for checks after 0s"
    );
    assert_eq!(s.count(HANDOFF), 0, "{session} {after} {waited}");
    assert!(!store.0.join("handoffs").exists());
}

#[test]
fn negative_control_a_hand_session_a_short_wait_another_sessions_item_and_handoff_after_0_are_left_alone_ar_6496(
) {
    // a hand session: no AGENT_QUEUE_ITEM, however long it waits
    ends_at_its_bound("", 1, 60);
    // a dispatched session whose wait ends before HANDOFF_AFTER (its default, 2400)
    ends_at_its_bound("ship", 2400, 60);
    // another session's item: this session's launch item is not the one landing
    ends_at_its_bound("other", 1, 60);
    // HANDOFF_AFTER=0 turns it off
    ends_at_its_bound("ship", 0, 60);
}

#[test]
fn a_handoff_agent_queue_refuses_is_asked_once_and_the_wait_goes_on_ar_6496() {
    let (s, store, top) = (
        Script::new(),
        Scratch::new("handoff-store"),
        Scratch::new("handoff-top"),
    );
    pending(&s, &store.0, "ship", &top.0);
    // the check is still pending at the first read and green at the second
    s.ok(ROLLUP, GREEN);
    s.on(HANDOFF, 2, "", REFUSED);
    assert_eq!(landing(&["42", "--item", "ship"], 60).wait_checks(), Ok(()));
    assert_eq!(s.count(HANDOFF), 1);
    assert_eq!(s.count(WATCH), 2);
}
