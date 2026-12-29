//! The gates that tie a PR to its item before anything is touched: an item taken from the session takes only its own
//! PR (own_item), and a MERGED PR is the item's only by a tie (own_merged).

use super::super::tests::scripted;
use super::super::Land;
use crate::json;
use crate::land::gate::Stop;
use crate::test_util::calls::Script;

/// The read of the PR's body (read_body).
const BODY: &str = "pr-view";

/// A landing of o/r#42 on ITEM, the item taken from FROM, whose record is IT (JSON).
fn taken(s: &Script, item: &str, from: &str, it: &str) -> Land {
    let mut l = scripted(s, "");
    l.c.item = item.into();
    l.c.pr_ref = "o/r#42".into();
    l.c.it = json::parse(it).unwrap();
    l.implied = from.into();
    l
}

fn refused(end: Result<(), Stop>) -> String {
    match end {
        Err(Stop::Die(why)) => why,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// ar-3047, home-config #1195: two subagents of one coordinator share its session id, and `agent-queue mine` can return
/// a sibling's item.
#[test]
fn a_sibling_item_that_agent_queue_mine_returns_refuses_a_pr_whose_body_does_not_name_it() {
    let s = Script::new();
    s.ok(BODY, "The change.\n\nRemoved: none, a test body\n");
    let mut l = taken(&s, "qualify", "agent-queue mine", r#"{"open_pr":"o/r#41"}"#);
    let why = refused(l.own_item());
    assert!(why.starts_with("#42 (o/r#42) may be a side fix, not qualify's work, taken from agent-queue mine: its body has no \"Item: qualify\" line and qualify does not record it."), "{why}");
    // nothing but the body was read
    assert_eq!(s.log().len(), 1);
    // NEGATIVE CONTROL: --item names it, so nothing is implied and the same PR is taken.
    let mut l = taken(&s, "qualify", "", r#"{"open_pr":"o/r#41"}"#);
    assert_eq!(l.own_item(), Ok(()));
}

#[test]
fn a_pr_whose_body_names_another_item_is_that_items_work_and_one_naming_this_item_is_taken_ar_3047()
{
    let s = Script::new();
    s.ok(BODY, "The change.\n\nItem: other-item\n")
        .ok("agent-queue show other-item", "{}");
    let mut l = taken(&s, "fix-crash", "$AGENT_QUEUE_ITEM", "{}");
    let why = refused(l.own_item());
    assert!(why.contains("its body names its item, other-item. Pass --item other-item for the item #42 is the work of"), "{why}");
    drop(s);
    // NEGATIVE CONTROL: a body that names this item is taken, though open_pr names an earlier PR.
    let s = Script::new();
    s.ok(BODY, "The change.\n\nItem: fix-crash\n");
    let mut l = taken(
        &s,
        "fix-crash",
        "$AGENT_QUEUE_ITEM",
        r#"{"open_pr":"o/r#41"}"#,
    );
    assert_eq!(l.own_item(), Ok(()));
    assert_eq!(s.count("agent-queue"), 0);
}

/// ar-3970: unity-core-playground#2985, a coordinator's bare agent-land on an iOS side fix took its overnight release
/// watch from `agent-queue mine` and closed it.
#[test]
fn a_side_fix_whose_body_names_no_item_or_a_placeholder_does_not_take_the_sessions_item() {
    for (body, from) in [
        ("The iOS export fix.\n", "agent-queue mine"),
        ("The iOS export fix.\n\nItem: <slug>\n", "$AGENT_QUEUE_ITEM"),
    ] {
        let s = Script::new();
        // a placeholder names a slug no item has
        s.ok(BODY, body).on("agent-queue show", 1, "", "");
        let mut l = taken(&s, "watch-beta", from, "{}");
        let why = refused(l.own_item());
        assert!(
            why.contains(&format!(
                "taken from {from}: its body has no \"Item: watch-beta\" line"
            )),
            "{why}"
        );
        assert!(
            why.contains(
                "add that line to the body or pass --item watch-beta; else give it its own item"
            ),
            "{why}"
        );
        // nothing but reads: the body, and the queue for the slug it names
        assert_eq!(s.count("pr-edit") + s.count("agent-queue set"), 0);
    }
}

#[test]
fn a_queue_locked_while_the_named_item_is_read_refuses_with_a_re_run() {
    let s = Script::new();
    s.ok(BODY, "Item: other-item\n")
        .on("agent-queue show other-item", crate::EX_TEMPFAIL, "", "");
    let mut l = taken(&s, "fix-crash", "agent-queue mine", "{}");
    let why = refused(l.own_item());
    assert_eq!(
        why,
        "the queue is locked by another writer: nothing touched, re-run"
    );
}

/// A merged PR is not tied to this checkout by own_head, so a bare number read against the wrong repo (ar-886, 2026-11-07
/// recorded an unrelated o/r#595) is refused unless the item records it, the body names the item or its head is in HEAD.
#[test]
fn a_merged_pr_that_is_not_the_items_is_refused_and_one_whose_body_names_the_item_is_taken_crlf_or_not(
) {
    let s = Script::new();
    s.ok(BODY, "Item: some-other-item\r\n");
    // its head is not in HEAD
    s.on("git merge-base --is-ancestor", 1, "", "");
    let mut l = taken(&s, "p3", "", "{}");
    l.c.head = "0000000000000000000000000000000000000001".into();
    l.c.head_ref = "agent-7".into();
    match l.own_merged() {
        Err(Stop::Fail("match", why)) => {
            assert!(
                why.starts_with("#42 (o/r#42, from agent-7) is merged, and nothing ties it to p3"),
                "{why}"
            );
            assert!(why.contains("with --repo <owner>/<repo>"), "{why}");
        }
        other => panic!("not a stop at match: {other:?}"),
    }
    drop(s);
    // NEGATIVE CONTROL
    let s = Script::new();
    s.ok(BODY, "The change.\r\n\r\nItem: p3\r\n");
    let mut l = taken(&s, "p3", "", "{}");
    assert_eq!(l.own_merged(), Ok(()));
    drop(s);
    // the item records the PR: no read at all
    let s = Script::new();
    let mut l = taken(&s, "p3", "", r#"{"pr":"o/r#42"}"#);
    assert_eq!(l.own_merged(), Ok(()));
    assert!(s.log().is_empty());
}
