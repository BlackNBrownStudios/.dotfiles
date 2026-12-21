//! The one audit writer: a row run through [`run`] writes its line, whichever surface asked.

use super::*;
use crate::audit::Entry;
use serde_json::json;
use std::cell::RefCell;

thread_local! {
    static LINES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

fn catch(e: &Entry) {
    LINES.with(|l| l.borrow_mut().push(e.clone()));
}

fn taken() -> Vec<Entry> {
    LINES.with(|l| l.take())
}

fn who<'a>(actor: &'a str, via: &'static str) -> Audit<'a> {
    Audit {
        sink: catch,
        ..Audit::new(actor, via)
    }
}

fn ctx_for<'a>(fake: &'a Fake, audit: Option<Audit<'a>>) -> Ctx<'a> {
    Ctx {
        gather,
        kind,
        audit,
        ..Ctx::new(fake)
    }
}

#[test]
fn an_action_from_each_surface_writes_one_line_under_that_surface() {
    taken();
    for via in ["cli", "hub", "web"] {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = ctx_for(&fake, Some(who("ken", via)));
        let park = find("item-requeue").unwrap();
        run(&park, &args(&[("target", "a-1")]), true, &ctx).unwrap();
        let lines = taken();
        assert_eq!(lines.len(), 1, "{via}: {lines:?}");
        let e = &lines[0];
        assert_eq!(
            (e.actor.as_str(), e.verb.as_str(), e.target.as_str()),
            ("ken", "item.requeued", "a-1")
        );
        assert_eq!((e.via.as_str(), e.ok()), (via, true));
        assert!(fake.0.borrow().len() == 1, "{via}: the row ran once");
    }
}

#[test]
fn a_row_refused_or_failed_is_one_failed_line_and_an_unconfirmed_one_none() {
    taken();
    let fake = Fake(RefCell::new(vec![]));
    let ctx = ctx_for(&fake, Some(who("ken", "web")));
    let park = find("item-requeue").unwrap();
    run(&park, &args(&[]), true, &ctx).unwrap_err();
    let lines = taken();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].result, "failed: item-requeue needs target");
    // Negative control: a row that wants a confirm and has none asks a question, it is no action.
    let need = table()
        .into_iter()
        .find(|d| d.confirm != Confirm::No && !d.is_view())
        .unwrap();
    run(&need, &args(&[]), false, &ctx).unwrap_err();
    assert!(taken().is_empty());
}

#[test]
fn a_view_or_a_context_with_no_actor_writes_nothing() {
    taken();
    let fake = Fake(RefCell::new(vec![]));
    let ctx = ctx_for(&fake, Some(who("ken", "web")));
    for v in table().into_iter().filter(Def::is_view) {
        let _ = run(&v, &args(&[]), false, &ctx);
    }
    assert!(taken().is_empty(), "a view is a read");
    let ctx = ctx_for(&fake, None);
    run(
        &find("item-requeue").unwrap(),
        &args(&[("target", "a-1")]),
        true,
        &ctx,
    )
    .unwrap();
    assert!(taken().is_empty(), "nobody asked on the record");
}

#[test]
fn a_name_with_no_row_is_one_refusal_with_what_was_sent() {
    taken();
    let fake = Fake(RefCell::new(vec![]));
    let ctx = ctx_for(&fake, Some(who("ken", "web")));
    let sent = args(&[("target", "t"), ("hours", "8"), ("confirm", "1")]);
    let f = run_named("gone", &sent, true, &ctx).unwrap_err();
    assert_eq!(f.kind, Fail::Refused);
    let lines = taken();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (lines[0].verb.as_str(), lines[0].target.as_str()),
        ("action.refused", "t")
    );
    assert_eq!(lines[0].to, json!({"hours": "8"}));
    assert!(!lines[0].ok());
    assert!(fake.0.borrow().is_empty());
}

#[test]
fn every_param_a_row_takes_is_recorded_and_text_only_as_its_length() {
    let a = Audit::new("ken", "web");
    let mut missing = vec![];
    for d in table() {
        for p in d.params {
            let e = audited::entry(&d, &args(&[(p.name, "v")]), &a);
            let key = if p.name == "text" { "chars" } else { p.name };
            if e.target != "v" && e.to.get(key).is_none() {
                missing.push(format!("{}.{}", d.name, p.name));
            }
        }
    }
    assert!(missing.is_empty(), "not recorded: {missing:?}");
    // Negative control: a field the row does not declare is not recorded.
    let lock = find("sprint-lock").unwrap();
    let e = audited::entry(&lock, &args(&[("target", "t"), ("nope", "v")]), &a);
    assert_eq!((e.target.as_str(), &e.to), ("t", &serde_json::Value::Null));
    let e = audited::entry(
        &lock,
        &args(&[
            ("target", "dotfiles"),
            ("profile", "personal"),
            ("hours", "8"),
        ]),
        &a,
    );
    assert_eq!(
        (e.verb.as_str(), e.target.as_str()),
        ("project.sprint-locked", "personal dotfiles")
    );
    assert_eq!(e.to, json!({"hours": "8"}));
    let say = find("shepherd-say").unwrap();
    let e = audited::entry(&say, &args(&[("target", "t"), ("text", "land #12")]), &a);
    assert_eq!(e.to, json!({"chars": 8}));
    assert!(!serde_json::to_string(&e).unwrap().contains("land"));
}

#[test]
fn a_row_with_no_target_param_names_its_first_required_one() {
    let a = Audit::new("ken", "web");
    let add = find("item-add").unwrap();
    let e = audited::entry(
        &add,
        &args(&[("project", "dotfiles"), ("mode", "plan")]),
        &a,
    );
    assert_eq!(
        (e.verb.as_str(), e.target.as_str()),
        ("item.added", "dotfiles")
    );
    assert_eq!(e.to, json!({"mode": "plan"}));
    let mode = find("machine-mode").unwrap();
    let e = audited::entry(&mode, &args(&[("mode", "away")]), &a);
    assert_eq!(e.target, "away");
    // Negative control: a row with a `TARGET` param keeps its other required params in `to`.
    let bump = find("item-bump").unwrap();
    let e = audited::entry(
        &bump,
        &args(&[("target", "fix-x"), ("priority", "high")]),
        &a,
    );
    assert_eq!(
        (e.target.as_str(), &e.to),
        ("fix-x", &json!({"priority": "high"}))
    );
}

#[test]
fn board_and_focus_rows_preserve_audit_names_once_on_each_surface() {
    taken();
    for via in ["cli", "hub", "web"] {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = ctx_for(&fake, Some(who("ken", via)));
        let board = args(&[
            ("verb", "done"),
            ("profile", "home"),
            ("project", "demo"),
            ("owner", "human"),
            ("raw", "- [ ] work"),
            ("proof", "pr:3"),
        ]);
        run_named("board-write", &board, false, &ctx).unwrap();
        let lines = taken();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (
                lines[0].verb.as_str(),
                lines[0].target.as_str(),
                lines[0].via.as_str()
            ),
            ("board.done", "demo - [ ] work", via)
        );
        assert_eq!(lines[0].to, json!({"proof":"pr:3"}));
        let focus = args(&[
            ("profile", "home"),
            ("target", "demo"),
            ("prio", "focus"),
            ("hours", "2"),
        ]);
        run_named("project-focus", &focus, false, &ctx).unwrap();
        let lines = taken();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (lines[0].verb.as_str(), lines[0].target.as_str()),
            ("project.prio-set", "demo")
        );
        assert_eq!(
            lines[0].to,
            json!({"profile":"home","prio":"focus","hours":"2"})
        );
    }
}

#[test]
fn ask_and_proposal_rows_keep_their_audit_names_once_per_surface() {
    for via in ["web", "cli", "hub"] {
        for (row, verb) in [
            ("ask-answer", "ask.answered"),
            ("ask-park", "ask.parked"),
            ("ask-unpark", "ask.unparked"),
            ("proposal-accept", "proposal.accepted"),
            ("proposal-reject", "proposal.rejected"),
        ] {
            taken();
            let fake = Fake(RefCell::new(vec![]));
            let mut sent = args(&[("target", "a1")]);
            if row == "ask-answer" {
                sent.insert("answer".into(), "yes".into());
            }
            run_named(row, &sent, false, &ctx_for(&fake, Some(who("ken", via)))).unwrap();
            let lines = taken();
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].verb, verb);
            assert_eq!(lines[0].target, "a1");
            assert_eq!(lines[0].via, via);
            assert!(lines[0].ok());
        }
    }
}
