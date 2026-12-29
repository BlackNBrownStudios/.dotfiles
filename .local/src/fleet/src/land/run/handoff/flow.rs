//! The wait handoff driven over a scripted `agent-queue handoff` and checkout read (`test_util::calls`): a dispatched
//! session's checks wait that passes HANDOFF_AFTER hands its item off and exits 6, with the landing command in its note
//! (ar-6496). These were agent_land_checks.bats cases, which ran the agent-land binary over an agent-queue stub on PATH.

use std::time::Duration;

use super::super::args::Args;
use super::super::checks::flow::checks_failed;
use super::super::tests::scripted;
use super::super::Land;
use super::{word_of, HANDED_OFF, REPO_LAND_WRAPPER};
use crate::land::gate::Stop;
use crate::test_util::calls::Script;
use crate::test_util::Scratch;

const HANDOFF: &str = "agent-queue handoff";
/// The checkout read that finds the repo's own landing wrapper (handoff_cmd).
const TOP: &str = "rev-parse --show-toplevel";
const NOTE: &str = "ship-land-o-r-42.md";
const PLAN: &str = "/p/plan.md";
const TIMED_OUT: &str = "timed out waiting for checks after 0s";

/// The words of a landing of item ship's PR 42 with PLAN and its phase "the phase".
fn planned(plan: &str) -> [&str; 7] {
    [
        "42",
        "--item",
        "ship",
        "--plan",
        plan,
        "--phase",
        "the phase",
    ]
}

fn wrapper() -> &'static str {
    REPO_LAND_WRAPPER.trim_end()
}

/// One handoff's world: the script, the handoffs store, and the checkout the toplevel read names.
struct World {
    s: Script,
    store: Scratch,
    repo: Scratch,
}

impl World {
    /// A world whose checkout holds the repo's landing wrapper when WRAPPED.
    fn new(wrapped: bool) -> World {
        let (s, store, repo) = (
            Script::new(),
            Scratch::new("handoffs"),
            Scratch::new("repo"),
        );
        if wrapped {
            crate::test_util::write(&repo.0.join(wrapper()), "");
        }
        s.ok(TOP, &repo.0.display().to_string());
        World { s, store, repo }
    }

    /// The landing of item ship's PR o/r#42 by ARGV, in ship's own session, waited past its HANDOFF_AFTER of 1s.
    fn waited(&self, argv: &[&str]) -> Land {
        let mut argv = crate::call::strs(argv);
        let a = Args::read(&mut argv).ok().unwrap();
        let mut l = scripted("");
        l.argv = argv;
        (l.c.item, l.c.plan, l.c.phase) = (a.item, a.plan, a.phase);
        l.c.method = (if a.merge_commit {
            "--merge"
        } else {
            "--squash"
        })
        .into();
        (l.c.pr_ref, l.c.launch_item) = ("o/r#42".into(), "ship".into());
        l.handoff_store = Some(self.store.0.clone());
        l.k.handoff_after = 1;
        l.t0 -= Duration::from_secs(5);
        l
    }

    /// The note of a landing by ARGV that agent-queue took the handoff of.
    fn handed_off(&self, argv: &[&str]) -> String {
        self.s.ok(HANDOFF, "");
        assert_eq!(
            self.waited(argv).wait_handoff("checks"),
            Err(Stop::Exit(HANDED_OFF))
        );
        self.note()
    }

    fn note(&self) -> String {
        std::fs::read_to_string(self.store.0.join(NOTE)).unwrap()
    }
}

/// The NEGATIVE CONTROL for the wrapper too: a repo with no landing wrapper keeps the bare agent-land argv (ar-8795).
#[test]
fn a_dispatched_sessions_checks_wait_past_handoff_after_hands_its_item_off_awaiting_the_pr_and_exits_6_ar_6496(
) {
    let w = World::new(false);
    w.s.ok(
        HANDOFF,
        "ship: handed off (1 of 2) to wait on o/r#42 in review\n",
    );
    assert_eq!(
        w.waited(&planned(PLAN)).wait_checks(),
        Err(Stop::Exit(HANDED_OFF))
    );
    // it hands off before it reads a check, and asks agent-queue once, awaiting the PR, with its note
    let log = w.s.log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[0].ends_with(TOP));
    let want = format!(
        "{HANDOFF} ship --note {} --await o/r#42 --dir ",
        w.store.0.join(NOTE).display()
    );
    assert!(log[1].starts_with(&want), "{}", log[1]);
    let note = w.note();
    assert!(
        note.starts_with("# ship: landing #42 (o/r#42) handed off while waiting on its checks\n")
    );
    assert!(
        note.contains("\n    agent-land 42 --item ship --plan /p/plan.md --phase the\\ phase\n"),
        "{note}"
    );
    assert!(!note.contains(wrapper()));
}

#[test]
fn a_handoff_note_names_a_relative_plan_by_its_absolute_path_since_the_landing_may_leave_that_cwd_ar_10329(
) {
    let note = World::new(false).handed_off(&planned("plan.md"));
    let abs = std::env::current_dir().unwrap().join("plan.md");
    let want = format!(
        "agent-land 42 --item ship --plan {} --phase",
        word_of(&abs.display().to_string())
    );
    assert!(note.contains(&want), "{note}");
}

#[test]
fn the_handoff_note_of_a_repo_with_a_landing_wrapper_names_it_with_only_the_flags_it_takes_ar_8795()
{
    let w = World::new(true);
    let note = w.handed_off(&planned(PLAN));
    let want = format!(
        "\n    {}/{} --title <the PR title, used only if no PR is open> --item ship --plan /p/plan.md --phase the\\ phase\n",
        w.repo.0.display(),
        wrapper()
    );
    assert!(note.contains(&want), "{note}");
    assert!(!note.contains("agent-land 42"));
}

#[test]
fn a_landing_the_wrapper_cannot_express_a_merge_commit_keeps_the_bare_agent_land_argv_ar_8795() {
    let note = World::new(true).handed_off(&["42", "--item", "ship", "--merge-commit"]);
    assert!(
        note.contains("\n    agent-land 42 --item ship --merge-commit\n"),
        "{note}"
    );
    assert!(!note.contains(wrapper()));
}

/// A case: its name, and what it sets on a landing that would hand off.
type Case = (&'static str, fn(&mut Land));

/// NEGATIVE CONTROL: no handoff is scripted, so any ask of agent-queue panics as an unscripted call.
#[test]
fn a_hand_session_another_items_session_a_dry_run_a_short_wait_and_handoff_after_0_wait_to_their_own_bound(
) {
    let cases: [Case; 5] = [
        ("a hand session", |l| l.c.launch_item.clear()),
        ("another item's session", |l| {
            l.c.launch_item = "other".into()
        }),
        ("a dry run", |l| l.c.dry = true),
        ("a wait short of HANDOFF_AFTER", |l| {
            l.k.handoff_after = 3600
        }),
        ("HANDOFF_AFTER 0", |l| l.k.handoff_after = 0),
    ];
    for (case, set) in cases {
        let w = World::new(false);
        let mut l = w.waited(&["42", "--item", "ship"]);
        set(&mut l);
        l.k.wait_timeout = 0;
        assert_eq!(checks_failed(l.wait_checks()), TIMED_OUT, "{case}");
        assert_eq!(w.s.log(), Vec::<String>::new(), "{case}");
        assert!(!w.store.0.join(NOTE).exists(), "{case}");
    }
}

#[test]
fn a_handoff_agent_queue_refuses_is_asked_once_and_the_wait_goes_on_to_its_bound_ar_6496() {
    let w = World::new(false);
    w.s.on(HANDOFF, 2, "", "agent-queue: ship has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session\n");
    let mut l = w.waited(&["42", "--item", "ship"]);
    assert_eq!(l.wait_handoff("checks"), Ok(()));
    l.k.wait_timeout = 0;
    assert_eq!(checks_failed(l.wait_checks()), TIMED_OUT);
    assert_eq!(w.s.count(HANDOFF), 1);
}
