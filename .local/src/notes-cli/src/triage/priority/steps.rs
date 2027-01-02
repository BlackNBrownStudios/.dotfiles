//! The `--priority` pass from the board to its tags, against stand-in programs.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;
use serde_json::json;

const FEATURE: &str = r#"{"n":1,"priority":"normal","why":"feature"}"#;

fn list() -> Vec<reasons::Reason> {
    reasons::load().expect("the repo's reason list")
}

/// A model whose first call answers `first` and every later one runs `then`.
fn model(first: &str, then: &str) -> String {
    let answer = |lines: &str| {
        format!("echo INBOX-TRIAGE-START; printf '%s\\n' {lines}; echo INBOX-TRIAGE-END")
    };
    let then = match then.strip_prefix("exit") {
        Some(_) => then.to_string(),
        None => answer(then),
    };
    let body = format!(
        "if [ -e \"$d/asked\" ]; then {then}; else touch \"$d/asked\"; {}; fi",
        answer(first)
    );
    arm("agentctl-run", &body)
}

fn row(id: &str, project: &str, owner: &str) -> Value {
    json!({"id": id, "project": project, "owner": owner, "state": "open", "type": "fix",
        "untriaged": true, "text": format!("fix(a): {id}"), "raw": format!("- {id}"), "line": 4})
}

fn tags(s: &Stubs) -> Vec<String> {
    let of = s.after("notes ptask ").into_iter();
    of.filter(|c| c.contains("tag ")).collect()
}

#[test]
fn a_reason_off_the_list_gives_way_to_the_first_of_its_priority() {
    let mut short = list();
    short.retain(|r| r.slug != "feature");
    let first = short.iter().find(|r| r.priority == "normal").unwrap();
    let got = closest_reason("blocks-work", "normal", &short);
    assert_eq!(got.as_ref(), Some(&first.slug));
    assert_eq!(closest_reason("x", "no-such", &short), None);
}

#[test]
fn a_tag_names_its_row_by_id_or_by_its_line() {
    let (mut p, s) = stubbed(&model(&format!("'{FEATURE}'"), "exit 1"));
    let r = [row("nc-1", "nc", "human")];
    assert_eq!(p.priority_batch("nc", "human", &r, false, &list()), Ok(()));
    let (mut q, t) = stubbed(&model(&format!("'{FEATURE}'"), "exit 1"));
    let mut plain = row("x", "nc", "agent");
    plain["id"] = Value::Null;
    assert_eq!(
        q.priority_batch("nc", "agent", &[plain], false, &list()),
        Ok(())
    );
    assert_eq!(tags(&s), ["nc tag --why feature nc-1"]);
    assert_eq!(
        tags(&t),
        ["nc --owner agent --exact tag --why feature -- - x"]
    );
    assert_eq!((p.tagged, q.tagged), (1, 1));
}

/// Two rows that keep #normal: the model gives the second a reason of another level.
fn kept_normal(then: &str) -> (Result<(), i32>, Pass, Stubs) {
    let first = format!(r#"'{FEATURE}' '{{"n":2,"priority":"high","why":"blocks-work"}}'"#);
    let (mut p, s) = stubbed(&model(&first, then));
    p.reasons = true;
    let rows = ["nc-1", "nc-2"].map(|id| {
        let mut r = row(id, "nc", "agent");
        r["untriaged"] = json!(false);
        r["priority"] = json!("normal");
        r
    });
    let got = p.priority_batch("nc", "agent", &rows, false, &list());
    (got, p, s)
}

#[test]
fn a_wrong_reason_is_asked_once_more_alone_then_written_as_the_closest() {
    let (got, p, s) = kept_normal(r#"'{"n":1,"priority":"high","why":"blocks-work"}'"#);
    assert_eq!((got, p.tagged), (Ok(()), 2));
    let want = ["nc-1", "nc-2"].map(|id| format!("nc --owner agent tag --why feature {id}"));
    assert_eq!(tags(&s), want);
    assert_eq!(s.after("agentctl-run").len(), 2);
    let said = s.lines("prompt");
    let asked = |head: &str| said.iter().filter(|l| l.contains(head)).count();
    assert_eq!((asked("[nc-1] (keeps #normal: "), asked("[nc-2]")), (1, 2));
}

/// The first answers are written either way, so only a budget stop is the batch's own failure.
#[test]
fn a_failed_second_ask_is_not_the_batchs_unless_the_budget_stopped() {
    for (then, want) in [("exit 1", Ok(())), ("exit 75", Err(75))] {
        let (got, p, _s) = kept_normal(then);
        assert_eq!((got, p.tagged), (want, 1), "{then}");
    }
}

#[test]
fn an_unanswered_row_is_counted_and_a_refused_tag_is_not() {
    let (mut p, _s) =
        stubbed(&(model(&format!("'{FEATURE}'"), "exit 1") + &arm("notes ptask nc tag", "exit 1")));
    let rows = [row("nc-1", "nc", "human"), row("nc-2", "nc", "human")];
    assert_eq!(
        p.priority_batch("nc", "human", &rows, false, &list()),
        Ok(())
    );
    assert_eq!((p.kept, p.tagged, p.failed), (1, 0, 1));
}

#[test]
fn the_board_with_the_most_rows_is_asked_first() {
    for (exit, rc, asked) in [("exit 1", 1, vec!["nc", "ar"]), ("exit 75", 75, vec!["nc"])] {
        let cases = arm("notes board --json --later --waiting", "cat \"$d/board\"")
            + &arm("agentctl-run", exit);
        let (mut p, s) = stubbed(&cases);
        let rows =
            [("ar-1", "ar"), ("nc-1", "nc"), ("nc-2", "nc")].map(|(i, p)| row(i, p, "agent"));
        let board = json!({"rows": rows});
        std::fs::write(s.dir.join("board"), board.to_string()).unwrap();
        assert_eq!(p.priority_pass(), rc, "{exit}");
        let reported = s.after("agentctl report --name inbox-triage item=");
        assert_eq!(reported, asked, "{exit}");
    }
    let (mut p, _s) = stubbed(&arm("notes board", "exit 2"));
    assert_eq!(p.priority_pass(), 1);
}

#[test]
fn only_a_row_that_can_take_a_tag_and_needs_one_is_asked() {
    let with = |id: &str, set: Value| {
        let mut r = row(id, "nc", "agent");
        for (k, v) in set.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    };
    let tagged = json!({"untriaged": false, "priority": "low", "prio_why": "upkeep"});
    let no_why = json!({"untriaged": false, "priority": "high", "state": "doing"});
    let board = json!({
        "rows": [row("new", "nc", "agent"), with("epic", json!({"type": "epic"})),
            with("nobody", json!({"owner": null})), with("tagged", tagged),
            with("no-why", no_why), with("done", json!({"state": "done"})), row("far", "ar", "human")],
        "later": [row("later", "nc", "agent")],
        "waiting": [row("waiting", "nc", "agent")],
    });
    let asked = |p: &Pass| -> Vec<String> {
        let rows = p.priority_rows(&board);
        rows.iter().map(|r| field(r, "id").to_string()).collect()
    };
    let (mut p, _s) = stubbed("");
    assert_eq!(asked(&p), ["new", "far", "later", "waiting"]);
    p.only = "nc".into();
    assert_eq!(asked(&p), ["new", "later", "waiting"]);
    p.retag = "low".into();
    assert_eq!(asked(&p), ["new", "tagged", "later", "waiting"]);
    p.retag = String::new();
    p.reasons = true;
    assert_eq!(asked(&p), ["new", "no-why", "later", "waiting"]);
}

/// `ptask --exact` cannot tell two same lines of one lane apart.
#[test]
fn a_line_with_no_id_is_asked_only_when_its_lane_has_no_twin() {
    let plain = |raw: &str, owner: &str| {
        let mut r = row("x", "nc", owner);
        (r["id"], r["raw"]) = (Value::Null, json!(raw));
        r
    };
    let board = json!({"rows": [plain("- a", "agent"), plain("- a", "agent"), plain("- b", "agent"), plain("- b", "human"), plain("- c", "human")]});
    let (p, _s) = stubbed("");
    let asked = p.priority_rows(&board);
    let raws: Vec<&str> = asked.iter().map(|r| field(r, "raw")).collect();
    assert_eq!(raws, ["- b", "- b", "- c"]);
}
