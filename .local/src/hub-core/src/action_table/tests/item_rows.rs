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
            "agent-queue return a-1 --why not now",
        ),
        (
            "item-requeue",
            &[("target", "a-1")],
            "agent-queue move a-1 queued --if review",
        ),
        (
            "item-reopen",
            &[("target", "a-1"), ("why", "flaky gate")],
            "agent-queue reopen a-1 --why flaky gate",
        ),
        (
            "item-cancel",
            &[("target", "a-1")],
            "agent-queue cancel a-1",
        ),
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
