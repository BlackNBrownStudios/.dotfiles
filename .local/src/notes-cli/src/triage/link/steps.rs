//! The whole `--link` pass and the epic it files, against stand-in programs.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;
use serde_json::json;

const MENU: &str = r#"{"n":1,"system":"menu","of":"nc-e"}"#;

fn model(answer: &str) -> String {
    let body = format!("echo INBOX-TRIAGE-START; echo '{answer}'; echo INBOX-TRIAGE-END");
    arm("agentctl-run", &body)
}

/// The board of `$d/board`, and the system `menu` on nc and ar.
fn programs() -> String {
    let menu = |p: &str| {
        let call = format!("{} {p} ", crate::standing::SYSTEMS_BIN);
        arm(&call, r#"echo '[{"id":"menu"}]'"#)
    };
    arm("notes board --json", "cat \"$d/board\"") + &menu("nc") + &menu("ar")
}

fn row(id: &str, project: &str, owner: &str, text: &str) -> Value {
    json!({"id": id, "project": project, "owner": owner, "state": "open", "type": "fix",
        "text": text, "raw": format!("- [ ] {text}")})
}

fn epic(id: &str, text: &str) -> Value {
    json!({"id": id, "project": "nc", "owner": "human", "state": "open", "type": "epic",
        "text": text, "raw": format!("- [ ] {text}")})
}

fn board(s: &Stubs, rows: Value) {
    std::fs::write(s.dir.join("board"), json!({"rows": rows}).to_string()).unwrap();
}

/// The edits made, in order, each from its project on.
fn edits(s: &Stubs) -> Vec<String> {
    let of = s.after("notes ptask ").into_iter();
    of.filter(|c| c.contains(" edit ")).collect()
}

#[test]
fn each_row_goes_under_its_projects_epic_or_its_standing_one() {
    let (mut p, s) = stubbed(&(model(MENU) + &programs()));
    board(
        &s,
        json!([
            row("ar-1", "ar", "human", "fix(a): c"),
            row("zz-1", "zz", "human", "fix(a): d"),
            row("nc-2", "nc", "agent", "fix(a): b"),
            row("nc-1", "nc", "human", "fix(a): a"),
            epic("nc-e", "epic(menu): one outcome"),
            epic("nc-f", "epic(menu): Menu to standard"),
        ]),
    );
    assert_eq!(p.link_pass(), 0);
    // the project with the most rows first, a person's rows before an agent's; nc-e is not ar's
    let want = [
        "nc --exact edit --text fix(menu): a #of/nc-e -- - [ ] fix(a): a",
        "nc --owner agent --exact edit --text fix(menu): b #of/nc-e -- - [ ] fix(a): b",
        "ar --exact edit --link --text fix(menu): c -- - [ ] fix(a): c",
    ];
    assert_eq!(edits(&s), want);
    assert_eq!((p.linked, p.standing, p.kept, p.failed), (2, 1, 0, 0));
    let reported = s.after("agentctl report --name inbox-triage item=");
    assert_eq!(reported, ["nc", "ar"], "zz has no systems");
    let said = s.lines("prompt");
    for line in [
        "1. [nc-1] fix(a): a",
        "nc: menu",
        "nc-e\tnc\tepic(menu): one outcome",
    ] {
        assert!(said.contains(&line.to_string()), "{line}: {said:?}");
    }
    // a system's own standing epic is `--link`'s to find, never the model's to pick
    assert!(!said.iter().any(|l| l.contains("to standard")), "{said:?}");
}

#[test]
fn a_row_with_no_answer_stays_as_it_is() {
    let (mut p, s) = stubbed(&(model(r#"{"n":9}"#) + &programs()));
    board(&s, json!([row("nc-1", "nc", "human", "fix(a): a")]));
    assert_eq!((p.link_pass(), p.kept, edits(&s).len()), (0, 1, 0));
}

#[test]
fn a_failed_call_goes_on_to_the_next_project_and_a_budget_stop_ends_the_pass() {
    for (exit, rc, asked) in [("exit 1", 1, 2), ("exit 75", 75, 1)] {
        let (mut p, s) = stubbed(&(arm("agentctl-run", exit) + &programs()));
        let rows = [("nc-1", "nc"), ("ar-1", "ar")].map(|(i, p)| row(i, p, "human", "fix(a): a"));
        board(&s, json!(rows));
        assert_eq!(p.link_pass(), rc, "{exit}");
        let reported = s.after("agentctl report --name inbox-triage item=");
        assert_eq!(reported.len(), asked, "{exit}");
    }
    let (mut p, _s) = stubbed(&arm("notes board", "exit 2"));
    assert_eq!(p.link_pass(), 1);
}

/// The apply writes what the dry run showed: no new call, and no row it never showed.
#[test]
fn an_apply_writes_only_what_its_dry_run_kept() {
    let (mut p, s) = stubbed(&(model(MENU) + &programs()));
    let (one, two) = (
        row("nc-1", "nc", "human", "fix(a): a"),
        row("nc-2", "nc", "human", "fix(a): b"),
    );
    board(&s, json!([one, epic("nc-e", "epic(menu): one outcome")]));
    p.dry = true;
    assert_eq!(p.link_pass(), 0);
    let cache = s.dir.join("state/inbox-triage/link-nc.jsonl");
    assert!(cache.exists());
    assert_eq!(edits(&s).len(), 0);
    let calls = s.after("agentctl-run").len();

    board(
        &s,
        json!([one, two, epic("nc-e", "epic(menu): one outcome")]),
    );
    p.dry = false;
    assert_eq!(p.link_pass(), 0);
    let want = ["nc --exact edit --text fix(menu): a #of/nc-e -- - [ ] fix(a): a"];
    assert_eq!(edits(&s), want);
    assert_eq!(s.after("agentctl-run").len(), calls);
    assert!(!cache.exists(), "written, so the next pass asks afresh");
}

#[test]
fn a_cache_that_does_not_read_fails_its_project_and_asks_nothing() {
    let (mut p, s) = stubbed(&(model(MENU) + &programs()));
    board(&s, json!([row("nc-1", "nc", "human", "fix(a): a")]));
    std::fs::create_dir_all(s.dir.join("state/inbox-triage/link-nc.jsonl")).unwrap();
    assert_eq!(p.link_pass(), 1);
    assert_eq!(s.after("agentctl-run").len(), 0);
}

#[test]
fn a_proposed_epic_is_filed_once_and_takes_its_row() {
    let answer = r#"{"n":1,"system":"menu","epic":"epic(menu): one outcome"}"#;
    let add = arm(
        "notes ptask nc add",
        "echo '  - [ ] epic(menu): one outcome <!-- id:nc-9 -->'",
    );
    let (mut p, s) = stubbed(&(add + &model(answer) + &programs()));
    board(&s, json!([row("nc-1", "nc", "human", "fix(a): a")]));
    assert_eq!(p.link_pass(), 0);
    assert_eq!((p.new_epics, p.linked), (1, 1));
    let want = ["nc --exact edit --text fix(menu): a #of/nc-9 -- - [ ] fix(a): a"];
    assert_eq!(edits(&s), want);
}

#[test]
fn an_epic_is_new_a_twin_or_refused_with_notes_reason() {
    let printed = "echo 'epic(menu): x <!-- id:nc-9 -->'";
    let ok = |twin| Ok(Some(("nc-9".to_string(), twin)));
    for (says, want) in [
        (printed.to_string(), ok(false)),
        (format!("{printed}; exit 3"), ok(true)),
        (
            "echo one >&2; echo 'Error: full' >&2; echo >&2; exit 1".into(),
            Err("full".to_string()),
        ),
        ("exit 4".into(), Err("notes exited 4".into())),
        ("echo done".into(), Err("notes printed no epic id".into())),
    ] {
        let (mut p, _s) = stubbed(&arm("notes ptask nc add", &says));
        assert_eq!(p.epic_add("nc", "epic(menu): x"), want, "{says}");
    }
    let (mut p, s) = stubbed("");
    for text in ["fix(menu): x", "epic(Menu): x", "epic(menu): ", "epic(): x"] {
        assert!(p.epic_add("nc", text).is_err(), "{text}");
    }
    assert_eq!(s.calls().len(), 0);
}

#[test]
fn an_epics_id_is_the_last_id_word_of_its_comment() {
    for (out, want) in [
        ("epic(a): x <!--id:nc-1 -->", Some("nc-1")),
        ("epic(a): x <!-- was:id:z id:nc-1 xid:y -->", Some("nc-1")),
        (
            "epic(a): x <!-- id:nc-1 -->\nepic(a): y <!-- id:nc-2 -->",
            Some("nc-2"),
        ),
        ("fix(a): x <!-- id:nc-1 -->", None),
        ("epic(a): x id:nc-1", None),
    ] {
        assert_eq!(printed_id(out).as_deref(), want, "{out}");
    }
}
