//! The queue item rows and the repo hold the Flow tab offers.

use super::hold_rows::ran;
use super::*;

/// A row, the params it is posted, and the command it runs.
type Case = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

#[test]
fn each_item_row_runs_its_agent_queue_verb_after_a_confirm() {
    let cases: [Case; 4] = [
        (
            "item-return",
            &[("target", "a-1"), ("why", "not now")],
            "agent-queue return a-1 --class hand --why not now",
        ),
        (
            "item-requeue",
            &[("target", "a-1")],
            "agent-queue move a-1 queued --cause hand --if review",
        ),
        (
            "item-reopen",
            &[("target", "a-1"), ("why", "flaky gate")],
            "agent-queue reopen a-1 --why flaky gate",
        ),
        ("item-cancel", &[("target", "a-1")], "agent-queue drop a-1"),
    ];
    for (name, kv, want) in cases {
        let (r, said) = ran(name, kv, false);
        assert!(r.is_err(), "{name} ran unconfirmed");
        assert!(said.is_empty(), "{said:?}");
        let (r, said) = ran(name, kv, true);
        assert!(r.is_ok(), "{name}: {r:?}");
        assert_eq!(said, [want]);
    }
    // Negative controls: a return or reopen with no why, a flag for a slug.
    assert!(ran("item-return", &[("target", "a-1")], true).0.is_err());
    assert!(ran("item-reopen", &[("target", "a-1")], true).0.is_err());
    let (r, said) = ran("item-cancel", &[("target", "--all")], true);
    assert!(r.is_err() && said.is_empty());
    assert_eq!(audit_action(&find("item-return").unwrap()), "item.returned");
    assert_eq!(
        audit_action(&find("item-requeue").unwrap()),
        "item.requeued"
    );
}

/// A drag asks nothing: the row runs unconfirmed, after another item or first, and nothing else.
#[test]
fn item_place_runs_agent_queue_place_after_a_slug_or_first_and_nothing_else() {
    let (r, said) = ran("item-place", &[("target", "a-1"), ("after", "b-2")], false);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["agent-queue place a-1 --after b-2"]);
    let (r, said) = ran("item-place", &[("target", "a-1"), ("first", "1")], false);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["agent-queue place a-1 --first"]);
    // Negative controls: no anchor, both anchors, a flag for a slug, a `first` that is not the flag.
    for kv in [
        &[("target", "a-1")][..],
        &[("target", "a-1"), ("after", "b-2"), ("first", "1")],
        &[("target", "a-1"), ("after", "--clear")],
        &[("target", "--first"), ("first", "1")],
        &[("target", "a-1"), ("first", "yes")],
    ] {
        let (r, said) = ran("item-place", kv, true);
        assert!(r.is_err() && said.is_empty(), "{kv:?} ran: {said:?}");
    }
    assert_eq!(audit_action(&find("item-place").unwrap()), "item.placed");
}

#[test]
fn a_repo_hold_is_scoped_to_the_repo_and_refused_while_one_stands() {
    let kv = [
        ("target", "home-config"),
        ("hours", "4"),
        ("reason", "bad merge"),
    ];
    let (r, said) = ran("hold-repo", &kv, true);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["agent-hold set repo-home-config --by human --kind resource --until @15400 --scope home-config -- bad merge"]
    );
    // A dotted forge name keeps its dot in the scope and drops it from the resource.
    let (_, said) = ran("hold-repo", &[("target", ".github"), ("hours", "1")], true);
    assert!(
        said[0].contains("set repo-github ") && said[0].contains("--scope .github --"),
        "{said:?}"
    );
    // Negative controls: the repo already held, a flag for a repo, a span not offered.
    for kv in [
        [("target", ".dotfiles"), ("hours", "4")],
        [("target", "--all"), ("hours", "4")],
        [("target", "x"), ("hours", "48")],
    ] {
        let (r, said) = ran("hold-repo", &kv, true);
        assert!(r.is_err(), "{kv:?}");
        assert!(said.is_empty(), "{said:?}");
    }
}

/// nc-160: an item wired to its task runs `agent-queue link` with the row as `<project>:<id>`,
/// after a confirm, and a row in any other form runs nothing.
#[test]
fn item_link_wires_an_item_to_its_board_row_and_refuses_another_form() {
    let kv = &[("target", "a-1"), ("row", "notes-cockpit:nc-160")][..];
    let (r, said) = ran("item-link", kv, false);
    assert!(r.is_err() && said.is_empty(), "ran unconfirmed: {said:?}");
    let (r, said) = ran("item-link", kv, true);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(said, ["agent-queue link a-1 notes-cockpit:nc-160"]);
    assert_eq!(audit_action(&find("item-link").unwrap()), "item.linked");
    // Negative controls: no row, a bare id, a flag for a project, an id that is no row id, a flag for a slug.
    for kv in [
        &[("target", "a-1")][..],
        &[("target", "a-1"), ("row", "nc-160")],
        &[("target", "a-1"), ("row", "--free:nc-160")],
        &[("target", "a-1"), ("row", "notes-cockpit:nc160")],
        &[("target", "--all"), ("row", "notes-cockpit:nc-160")],
    ] {
        let (r, said) = ran("item-link", kv, true);
        assert!(r.is_err() && said.is_empty(), "{kv:?} ran: {said:?}");
    }
}

/// Answers `agent-queue show` with one item in `state`, and records every argv.
struct Shown(&'static str, RefCell<Vec<String>>);

impl Runner for Shown {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.1.borrow_mut().push(argv.join(" "));
        if argv.get(1).map(String::as_str) == Some("show") {
            if self.0 == "unreadable" {
                return Err("agent-queue show: locked".into());
            }
            return Ok(format!(r#"{{"slug":"a-1","state":"{}"}}"#, self.0));
        }
        Ok(String::new())
    }
}

/// One session on server `lab`, pane `%4`, that works `a-1`; `parked` and its `status` vary.
fn session(parked: bool, status: &str) -> sa::Session {
    sa::Session {
        target: "lab/x:1".into(),
        server: "lab".into(),
        pane: "%4".into(),
        parked,
        status: status.into(),
        item_ids: vec!["a-1".into()],
        ..sa::Session::default()
    }
}

fn one_session(parked: bool, status: &str) -> Snapshot {
    snapshot(vec![session(parked, status)])
}

fn snapshot(sessions: Vec<sa::Session>) -> Snapshot {
    Snapshot {
        agents: sessions
            .into_iter()
            .map(|s| (agent_core::agent::Agent::default(), s))
            .collect(),
        accounts: vec![],
    }
}

fn live(_: &dyn Runner) -> Snapshot {
    one_session(false, "busy")
}
fn parked(_: &dyn Runner) -> Snapshot {
    one_session(true, "busy")
}
fn at_a_dialog(_: &dyn Runner) -> Snapshot {
    one_session(false, "waiting")
}
fn two_panes(_: &dyn Runner) -> Snapshot {
    snapshot(vec![session(false, "busy"), session(false, "idle")])
}

fn comment(
    state: &'static str,
    gather: fn(&dyn Runner) -> Snapshot,
    kv: &[(&str, &str)],
) -> (Result<String, String>, Vec<String>) {
    let fake = Shown(state, RefCell::new(vec![]));
    let ctx = Ctx {
        gather,
        ..Ctx::new(&fake)
    };
    let r = run(&find("item-comment").unwrap(), &args(kv), false, &ctx).map_err(String::from);
    // `show` is the build's read, not a step: only what the row ran after it is compared.
    let said = fake
        .1
        .borrow()
        .iter()
        .filter(|s| !s.contains(" show "))
        .cloned()
        .collect();
    (r, said)
}

const NOTE: &[(&str, &str)] = &[("target", "a-1"), ("text", "use the new flag")];

/// The record comes first, so a send that fails loses nothing; the send goes to the pane the item
/// runs in, and only when the item is running.
#[test]
fn a_comment_is_recorded_and_a_running_items_session_is_typed_it() {
    let (r, said) = comment("running", live, NOTE);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        [
            "agent-queue comment a-1 --by human -- use the new flag",
            "agent-panel send --pane lab/%4 -- Comment from the human on a-1: use the new flag",
        ]
    );
    assert_eq!(
        audit_action(&find("item-comment").unwrap()),
        "item.commented"
    );
}

#[test]
fn a_comment_on_an_item_that_is_not_running_is_only_recorded() {
    let record = ["agent-queue comment a-1 --by human -- use the new flag"];
    for state in ["queued", "review", "done"] {
        let (r, said) = comment(state, live, NOTE);
        assert!(r.is_ok() && said == record, "{state}: {r:?} {said:?}");
    }
    // A running item with no one pane to type into: parked, at a dialog, in two panes, or in none.
    for gather in [parked, at_a_dialog, two_panes, |_: &dyn Runner| Snapshot {
        agents: vec![],
        accounts: vec![],
    }] {
        let (r, said) = comment("running", gather, NOTE);
        assert!(r.is_ok() && said == record, "{r:?} {said:?}");
    }
}

/// The record stands on agent-queue alone: a `show` that fails drops only the send.
#[test]
fn a_comment_is_recorded_when_the_item_cannot_be_read() {
    let (r, said) = comment("unreadable", live, NOTE);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        said,
        ["agent-queue comment a-1 --by human -- use the new flag"]
    );
}

/// A runner whose commands run as an agent session, as `kblab`'s do when a session calls it.
struct AsSession(Shown);

impl Runner for AsSession {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.0.run(argv)
    }

    fn as_session(&self) -> bool {
        true
    }
}

/// ar-11240: no `--by`, so agent-queue records the session, and no pane is typed the note, though
/// the item is running with a live session: a typed line reads as the human's words.
#[test]
fn a_sessions_comment_is_recorded_as_its_own_and_typed_into_no_pane() {
    let fake = AsSession(Shown("running", RefCell::new(vec![])));
    let ctx = Ctx {
        gather: live,
        ..Ctx::new(&fake)
    };
    let r = run(&find("item-comment").unwrap(), &args(NOTE), false, &ctx);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        *fake.0 .1.borrow(),
        ["agent-queue comment a-1 -- use the new flag"]
    );
}

#[test]
fn a_comment_with_no_text_or_a_flag_for_text_or_slug_runs_nothing() {
    for kv in [
        &[("target", "a-1")][..],
        &[("target", "a-1"), ("text", "")],
        &[("target", "a-1"), ("text", "--by")],
        &[("target", "--all"), ("text", "x")],
        &[("text", "x")],
    ] {
        let (r, said) = comment("running", live, kv);
        assert!(r.is_err() && said.is_empty(), "{kv:?}: {r:?} {said:?}");
    }
}
