//! What agent-queue and the switches say about a line, against stand-in programs.

use super::super::stub::{arm, stubbed};
use super::*;

const ITEM: &str = r#"{"slug":"validate-a","state":"running","review_pr":"o/r#7"}"#;

#[test]
fn the_switches_say_what_is_paused_held_and_off() {
    let says = "printf 'a\\tintake\\tpaused\\na\\tintake\\tpaused\\nb\\tdispatch\\toff\\nc\\tinbox\\toff\\nd\\tintake\\ton\\n'";
    let (mut p, _s) = stubbed(&arm("notes projects --switches", says));
    p.paused = vec!["old".into()];
    assert!(p.read_switches());
    assert_eq!(
        (p.paused.as_slice(), p.off.len()),
        (["a".to_string()].as_slice(), 1)
    );
    assert!(p.held.contains_key("b") && p.off.contains("c"));
    let (mut p, _s) = stubbed(&arm("notes projects --switches", "echo; exit 1"));
    assert!(!p.read_switches());
    assert_eq!(p.whys.len(), 1);
}

/// Why a line naming item validate-a and a PR of o/r is dropped, `show` and `list` answering so.
fn why(show: &str, list: &str) -> Result<Option<String>, String> {
    let cases = arm("agent-queue show validate-a --json", show) + &arm("agent-queue list", list);
    let (p, _s) = stubbed(&cases);
    p.validate_item_why("check(validate): o/r#7", &["item: validate-a".to_string()])
}

fn said(slug: &str, state: &str) -> Result<Option<String>, String> {
    Ok(Some(format!(
        "already in agent-queue: validate item {slug} is {state} for o/r#7"
    )))
}

#[test]
fn a_validate_line_is_its_items_copy_while_the_item_stands() {
    assert_eq!(
        why(&format!("echo '{ITEM}'"), "exit 9"),
        said("validate-a", "running")
    );
    // the named item is gone, or reviews another PR: any other of this PR stands for it, live first
    let list = r#"echo '[{"slug":"v1","state":"done","status":"ok","review_pr":"o/r#7"},{"slug":"v0","state":"queued","review_pr":"o/r#8"}]
{"slug":"v2","state":"queued","review_pr":"o/r#7"}'"#;
    assert_eq!(why("exit 1", list), said("v2", "queued"));
    assert_eq!(
        why(&format!("echo '{}'", ITEM.replace("#7", "#9")), list),
        said("v2", "queued")
    );
    let done = r#"echo '[{"slug":"v1","state":"done","status":"ok","review_pr":"o/r#7"}]'"#;
    assert_eq!(why("exit 1", done), said("v1", "done (ok)"));
    assert_eq!(why("exit 1", "echo '[]'"), Ok(None));
}

#[test]
fn a_queue_that_does_not_read_says_so_rather_than_no() {
    for (show, list, want) in [
        ("exit 2", ":", "agent-queue show validate-a failed (exit 2)"),
        ("echo '{'", ":", "agent-queue show validate-a did not parse"),
        ("exit 1", "exit 3", "agent-queue list failed (exit 3)"),
        ("exit 1", "echo '[{'", "agent-queue list did not parse"),
    ] {
        assert_eq!(why(show, list), Err(want.to_string()));
    }
}

#[test]
fn a_line_that_names_no_pr_is_looked_up_by_its_item_alone() {
    let (p, s) = stubbed(&arm("agent-queue show", "exit 1"));
    let details = ["item: validate-a".to_string()];
    assert_eq!(
        p.validate_item_why("check(validate): it", &details),
        Ok(None)
    );
    assert_eq!(s.calls(), ["agent-queue show validate-a --json"]);
}

/// The copies dropped from a verify, a validate and a plain line: (flag, lines kept in the pass,
/// dropped, held).
fn dropped(cases: &str) -> (bool, Vec<String>, u32, u32) {
    let (mut p, _s) = stubbed(cases);
    let line = |t: &str| Line {
        from: "nc".into(),
        raw: t.into(),
        text: t.into(),
        ..Default::default()
    };
    let (ok, rest) = p.drop_item_lines(vec![
        line("#from/s1 check(epics): verify ar-4819 the cards #of/ar-4819"),
        line("#from/s1 check(validate): validate-a o/r#7"),
        line("fix(a): b"),
    ]);
    (
        ok,
        rest.into_iter().map(|l| l.text).collect(),
        p.dropped,
        p.kept,
    )
}

#[test]
fn a_copy_leaves_and_one_that_could_not_be_settled_fails_the_pass() {
    let live = arm("agent-queue show", &format!("echo '{ITEM}'"));
    let plain = || vec!["fix(a): b".to_string()];
    assert_eq!(dropped(&live), (true, plain(), 2, 0));
    let stuck = live + &arm("notes ptask nc --exact inbox drop", "exit 1");
    assert_eq!(dropped(&stuck), (false, plain(), 0, 2));
    assert_eq!(
        dropped(&arm("agent-queue show", "exit 2")),
        (false, plain(), 1, 1)
    );
    // no such item: the line is work
    let gone = arm("agent-queue show", "exit 1") + &arm("agent-queue list", "echo '[]'");
    let (ok, rest, dropped, held) = dropped(&gone);
    assert_eq!((ok, rest.len(), dropped, held), (true, 2, 1, 0));
}
