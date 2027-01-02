//! Each verdict on a line, against stand-in programs: what it writes, and where the line goes when
//! the board, the gate or the door refuses it.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;
use serde_json::json;

const GATED: &str = "echo \"nc takes a session's row only as an evidenced fault\" >&2; exit 6";
const EPIC: &str = "echo '  - [ ] epic(menu): one outcome <!-- id:nc-9 -->'";

fn line(from: &str, text: &str) -> Line {
    Line {
        from: from.into(),
        raw: format!("- {text}"),
        text: text.into(),
        ..Default::default()
    }
}

fn rows(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

fn says(v: Value) -> Answer {
    Answer::parse(&v.to_string()).unwrap()
}

/// What the calls wrote to the record, each `<from>: <why>`.
fn left(s: &Stubs) -> Vec<String> {
    let of = s.after("notes ingest record --action left --from ");
    of.iter().map(|c| c.replacen(" --why ", ": ", 1)).collect()
}

#[test]
fn a_blocker_is_the_open_row_gated_on_its_item() {
    let row = |state: &str, tags: Value, cased: Value| json!({"rows": [{"id": "nc-1", "project": "nc", "state": state, "tags": tags, "tags_cased": cased}]});
    let held = Some(("nc".to_string(), "nc-1".to_string()));
    let text = "fix(a): b #from/s1 #why/blocks-work";
    let gate = json!(["outbox/s1"]);
    assert_eq!(
        blocker_of(text, &row("open", gate.clone(), json!(null))),
        held
    );
    assert_eq!(
        blocker_of(text, &row("open", json!([]), json!(["Outbox/S1"]))),
        held
    );
    for (text, board) in [
        (text, row("done", gate.clone(), json!(null))),
        (text, row("open", json!(["outbox/s2"]), json!(null))),
        ("fix(a): b", row("open", gate.clone(), json!(null))),
    ] {
        assert_eq!(blocker_of(text, &board), None, "{text}");
    }
    for blank in ["id", "project"] {
        let mut board = row("open", gate.clone(), json!(null));
        board["rows"][0][blank] = json!("");
        assert_eq!(blocker_of(text, &board), None, "no {blank}");
    }
}

/// A nice-to-have of the same item never files as the row that holds it up.
#[test]
fn an_unmarked_line_is_the_blocker_only_while_no_marked_one_waits() {
    let on = |raw: &str| {
        let board = json!({"rows": [{"id": "nc-1", "project": "nc", "state": "open", "tags": ["outbox/s1"]}], "inbox": {"lines": [{"raw": raw}]}});
        blocker_of("fix(a): b #from/s1", &board).is_some()
    };
    assert!(!on("- fix(c): d #from/s1 #why/blocks-work"));
    assert!(on("- fix(c): d #from/s1"));
    assert!(on("- fix(c): d #from/s2 #why/blocks-work"));
}

#[test]
fn a_lines_rows_file_under_the_epic_it_names() {
    for (rc, twin) in [("", false), ("; exit 3", true)] {
        let (mut p, s) = stubbed(&arm("notes ptask nc add", &format!("{EPIC}{rc}")));
        let l = line("nc", "fix a");
        let rc = p.file_routed(
            &l,
            "nc",
            "epic(menu): one outcome",
            rows(&["fix(a): b", "fix(c): d"]),
            vec![],
        );
        assert_eq!((rc, p.filed), (0, 1), "twin {twin}");
        assert_eq!(
            s.after("notes ptask nc add "),
            ["-- epic(menu): one outcome #new"]
        );
        assert_eq!(
            s.after("notes ptask nc --exact file "),
            ["--as fix(a): b #of/nc-9 --as fix(c): d #of/nc-9 -- - fix a"]
        );
    }
}

/// Rows with their own parent need no new epic, and a refused epic does not hold its rows back.
#[test]
fn rows_go_on_without_an_epic_they_do_not_need_or_cannot_have() {
    let (mut p, s) = stubbed(&arm("notes ptask nc add", "echo 'Error: full' >&2; exit 1"));
    let l = line("nc", "fix a");
    let epic = "epic(menu): one outcome";
    let own = rows(&["fix(a): b #of/nc-2"]);
    assert_eq!(p.file_routed(&l, "nc", epic, own, vec![]), 0);
    assert_eq!(s.after("notes ptask nc add ").len(), 0);
    let none = rows(&["fix(a): b"]);
    assert_eq!(p.file_routed(&l, "nc", epic, none, vec![]), 0);
    assert_eq!(s.after("notes ptask nc add ").len(), 1);
    let want = [
        "--as fix(a): b #of/nc-2 -- - fix a",
        "--as fix(a): b -- - fix a",
    ];
    assert_eq!(s.after("notes ptask nc --exact file "), want);
}

#[test]
fn a_new_epic_goes_again_when_its_rows_are_refused_and_a_standing_one_stays() {
    let door = "echo 'owner only' >&2; exit 4";
    let paused = "echo 'nc is paused for intake' >&2; exit 6";
    let dropped = |who: &str| vec![format!("--why {who}: its rows were not filed -- nc-9")];
    for (add, file, rc, drops) in [
        ("", door, 3, dropped("the board door")),
        ("", paused, 2, dropped("the board's intake")),
        ("; exit 3", door, 3, vec![]),
    ] {
        let cases = arm("notes ptask nc add", &format!("{EPIC}{add}"))
            + &arm("notes ptask nc --exact file", file);
        let (mut p, s) = stubbed(&cases);
        let (l, r) = (line("nc", "fix a"), rows(&["fix(a): b"]));
        let got = p.file_routed(&l, "nc", "epic(menu): one outcome", r, vec![]);
        assert_eq!(got, rc, "{add} {file}");
        assert_eq!(s.after("notes ptask nc drop "), drops, "{add} {file}");
    }
}

#[test]
fn a_gated_line_is_kept_as_an_improvement_or_dropped_when_that_is_refused_too() {
    let refused = arm("notes improve nc --check", "exit 3");
    let refused = refused.as_str();
    for (cases, text, rc, done) in [
        // a session's line with no home goes
        (refused, "fix(a): b #from/s1", 1, [0, 1, 0]),
        // one a shaping session takes, and a person's, are still offered as improvements
        (refused, "fix(a): b #from/s1 #size/l", 2, [1, 0, 0]),
        (refused, "fix(a): b", 2, [1, 0, 0]),
        ("", "fix(a): b #from/s1", 2, [1, 0, 0]),
        (
            "\"notes improve nc --why\"*) exit 1 ;;",
            "fix(a): b",
            1,
            [0, 0, 1],
        ),
    ] {
        let (mut p, s) = stubbed(cases);
        p.gate_why = format!("nc {}", crate::gate::GATE_MARK);
        assert_eq!(p.gate_refused("nc", "- raw", text, "nc"), rc, "{text}");
        let kept = s.after("notes improve nc --why ").len() as u32 - p.failed;
        assert_eq!([kept, p.dropped, p.failed], done, "{text}");
    }
}

/// The outbox is no project, so `notes improve` has no say on it.
#[test]
fn a_line_of_the_outbox_is_never_asked_about_as_board_work() {
    let (p, s) = stubbed(&arm("notes improve", "exit 3"));
    assert!(p.board_work_line("nc", "x"));
    assert!(!p.board_work_line("outbox", "x"));
    assert_eq!(s.calls().len(), 1);
}

#[test]
fn a_line_for_the_planner_waits_where_the_planner_reads_it() {
    let (mut p, s) = stubbed("");
    let l = line("nc", "do a");
    assert!(p.leave_for_plan(&l, "", "agent", "big", false));
    assert!(p.leave_for_plan(&l, "ar", "person", "big", false));
    let want = [
        "nc: plan: lane agent; big -- do a",
        "nc: plan: lane human; project ar; big -- do a",
    ];
    assert_eq!(left(&s), want);
}

/// The record names the words the inbox holds now: `notes inbox-plan` matches on them.
#[test]
fn an_outbox_line_is_left_by_the_words_its_new_inbox_holds() {
    let inbox = |row: &str| {
        arm("notes outbox move", "echo '  line: - do a'")
            + &arm("notes ptask nc inbox --json", &format!("echo '[{row}]'"))
    };
    let other = r#"{"raw":"- other","text":"other"},"#;
    let held = format!(r#"{other}{{"raw":"- do a","text":"do a"}}"#);
    let (mut p, s) = stubbed(&inbox(&held));
    let l = line("outbox", "#p:nc do a");
    assert!(p.leave_for_plan(&l, "nc", "agent", "big", false));
    assert_eq!(left(&s), ["nc: plan: lane agent; big -- do a"]);
    // moved already: not moved again
    assert!(p.leave_for_plan(&l, "nc", "agent", "big", true));
    assert_eq!(s.after("notes outbox move").len(), 1);
    for gone in ["", r#"{"raw":"- do a","text":""}"#] {
        let (mut p, s) = stubbed(&inbox(gone));
        assert!(!p.leave_for_plan(&l, "nc", "agent", "big", false));
        assert_eq!((p.failed, left(&s).len()), (1, 0), "{gone}");
    }
    let (mut p, s) = stubbed(&arm("notes outbox move", "exit 4"));
    assert!(!p.leave_for_plan(&l, "nc", "agent", "big", false));
    assert_eq!(left(&s).len(), 0);
}

#[test]
fn a_line_is_its_own_row_when_typed_and_the_planners_when_not() {
    let (mut p, _s) = stubbed(&arm("notes row types", "echo 'fix feat'"));
    assert_eq!(p.own_row("#agent fix(a): b"), "fix(a): b");
    assert_eq!(p.own_row("look at a"), "#plan look at a");
}

/// A filed line as its route holds it after the verdict: its row, its project, why it was left.
fn landed(cases: &str, from: &str, answer: Value) -> ([String; 3], Stubs) {
    let (mut p, s) = stubbed(cases);
    let lines = [line(from, "fix a")];
    let mut r = Route::new(&lines, json!({}));
    r.n = 1;
    p.land_verdict(&mut r, &says(answer), vec![], rows(&["fix(a): b"]), "w");
    let of = |m: &HashMap<usize, String>| m.get(&1).cloned().unwrap_or_default();
    ([of(&r.line_id), of(&r.line_dest), of(&r.line_left)], s)
}

#[test]
fn a_landed_line_is_known_by_its_row_and_a_refused_one_by_why() {
    let file = json!({"n": 1, "action": "file", "project": "nc"});
    let row = arm(
        "notes ptask nc --exact file",
        "echo '  - [ ] fix(a): b <!-- id:nc-1 -->'",
    );
    let (got, s) = landed(&row, "outbox", file.clone());
    assert_eq!(got, ["nc-1", "nc", ""]);
    assert_eq!(s.after("notes outbox move ").len(), 1);
    // moved, so it files from its new sheet with no --project
    let filed = s.after("notes ptask nc --exact file ");
    assert_eq!(filed, ["--why w --as fix(a): b -- - fix a"]);

    let (got, s) = landed("", "ar", file.clone());
    assert_eq!(got, ["", "nc", ""]);
    let filed = s.after("notes ptask ar --exact file ");
    assert_eq!(filed, ["--project nc --why w --as fix(a): b -- - fix a"]);

    let paused = "echo 'nc is paused for intake' >&2; exit 6";
    let (got, _s) = landed(
        &arm("notes ptask nc --exact file", paused),
        "nc",
        file.clone(),
    );
    assert_eq!(got, ["", "nc", "paused: nc: nc is paused for intake"]);

    let door = arm(
        "notes ptask nc --exact file",
        "echo 'owner only' >&2; exit 4",
    );
    let (got, s) = landed(&door, "nc", file.clone());
    assert_eq!(got, ["", "nc", ""]);
    assert_eq!(
        left(&s),
        ["nc: plan: lane agent; the door: owner only; w -- fix a"]
    );

    let (got, _s) = landed(
        &arm("notes ptask nc --exact file", "exit 1"),
        "nc",
        file.clone(),
    );
    assert_eq!(got, ["", "", ""]);
    let (got, s) = landed(&arm("notes outbox move", "exit 4"), "outbox", file);
    assert_eq!(got, ["", "", ""]);
    assert_eq!(s.after("notes ptask").len(), 0);
}

/// A dup's line joined another row, so a later repeat of it has no new row to join here.
#[test]
fn a_dup_names_its_project_and_no_row_of_its_own() {
    let (got, _s) = landed("", "nc", json!({"n": 1, "action": "dup", "id": "nc-4"}));
    assert_eq!(got, ["", "nc", ""]);
}

#[test]
fn an_epic_proposal_hangs_its_line_on_the_epic_it_files() {
    let add = arm("notes ptask nc add", EPIC);
    for (from, head, want) in [
        (
            "ar",
            "notes ptask ar --exact file ",
            "--dup nc-9 --owner human --project nc --why epic proposal: filed as new epic nc-9; w -- - epic(menu): one outcome",
        ),
        (
            "outbox",
            "notes ptask nc --exact file ",
            "--dup nc-9 --owner human --why epic proposal: filed as new epic nc-9; w -- - epic(menu): one outcome",
        ),
    ] {
        let (mut p, s) = stubbed(&add);
        let lines = [line(from, "epic(menu): one outcome")];
        let mut r = Route::new(&lines, json!({}));
        r.n = 1;
        let a = says(json!({"n": 1, "action": "file", "project": "nc"}));
        let got = p.apply_proposal(&mut r, &a, "nc", "", "w");
        assert_eq!(got.as_deref(), Some("nc"));
        assert_eq!(s.after(head), [want]);
        assert_eq!(s.after("notes outbox move").len(), usize::from(from == "outbox"));
    }
}

#[test]
fn an_epic_proposal_the_board_refuses_is_recorded_and_files_nothing() {
    let (mut p, s) = stubbed(&arm("notes ptask nc add", "echo 'Error: full' >&2; exit 1"));
    let lines = [line("nc", "epic(menu): one outcome")];
    let mut r = Route::new(&lines, json!({}));
    r.n = 1;
    let a = says(json!({"n": 1, "action": "file"}));
    assert_eq!(p.apply_proposal(&mut r, &a, "", "", "w"), None);
    assert_eq!((p.failed, p.filed), (1, 0));
    let want = ["--from nc --why epic proposal not filed: full -- epic(menu): one outcome"];
    assert_eq!(s.after("notes ingest record --action refused "), want);
}

/// A proposal `notes improve` refuses as board work is filed as the epic it is.
#[test]
fn a_proposed_improvement_that_is_board_work_files_as_the_epic() {
    let a = says(json!({"n": 1, "action": "improvement", "why": "x"}));
    let lines = [line("nc", "epic(menu): one outcome #from/s1")];
    for (check, added) in [("exit 3", 1), ("exit 0", 0)] {
        let cases = arm("notes improve nc --check", check) + &arm("notes ptask nc add", EPIC);
        let (mut p, s) = stubbed(&cases);
        p.board_v = json!({"projects": [{"project": "nc"}]});
        let mut r = Route::new(&lines, json!({}));
        r.n = 1;
        let got = p.apply_proposal(&mut r, &a, "", "x", "w");
        assert_eq!(got.as_deref(), Some("nc"));
        assert_eq!(s.after("notes ptask nc add ").len(), added, "{check}");
        assert_eq!(s.after("notes improve nc --why ").len(), 1 - added);
    }
}

const ANSWER: &str = r#"echo INBOX-TRIAGE-START; echo '{"n":1,"action":"skip","by":"human"}'; echo INBOX-TRIAGE-END"#;

/// The model's view of a line: rows and systems of its own project, or the whole board's for a
/// line no project owns yet.
#[test]
fn the_prompt_shows_an_inbox_line_its_closest_rows_and_an_outbox_line_the_board() {
    let long = "x".repeat(300);
    let cases = arm("agentctl-run", ANSWER)
        + &arm("notes row types", "echo fix")
        + &arm(
            "notes ptask nc similar",
            &format!("printf 'nc-3\\t80\\t{long}\\n'"),
        )
        + &arm("fleet-dispatch covered", "printf 'ar\\n\\nnc\\n'")
        + &arm(
            &format!("{} nc", crate::standing::SYSTEMS_BIN),
            r#"echo '[{"id":"nc-s"}]'"#,
        )
        + &arm(
            &format!("{} ar", crate::standing::SYSTEMS_BIN),
            r#"echo '[{"id":"ar-s"}]'"#,
        );
    let board = json!({"projects": [{"project": "nc"}, {"project": "ar"}], "rows": [{"id": "nc-8", "project": "nc", "owner": "agent", "state": "open", "type": "fix", "text": "fix(z): newest"}]});
    let ask = |from: &str| {
        let (mut p, s) = stubbed(&cases);
        p.board_v = board.clone();
        let got = p.route_ask(&[line(from, "fix a")]).unwrap();
        assert_eq!(got.len(), 1);
        let a = Answer::parse(&got[0]).unwrap();
        assert_eq!((a.action.as_str(), a.by.as_str()), ("skip", "model"));
        s.lines("prompt")
    };
    let has = |said: &[String], head: &str| {
        let at = said.iter().find_map(|l| l.strip_prefix(head));
        at.unwrap_or_default().to_string()
    };
    let own = ask("nc");
    assert_eq!(has(&own, "open: "), "");
    let closest = has(&own, "closest: ");
    assert!(closest.starts_with("1\tnc-3\t80\thuman\txxx"), "{closest}");
    assert_eq!(closest.chars().count(), 200);
    assert_eq!(has(&own, "systems: "), "nc: nc-s");
    assert_eq!(has(&own, "unattended: "), "ar, nc");
    let wide = ask("outbox");
    assert!(wide.iter().any(|l| l.contains("nc-8")), "{wide:?}");
    assert_eq!(has(&wide, "closest: "), "");
    assert!(wide.contains(&"systems: ar: ar-s".to_string()), "{wide:?}");
    assert!(wide.contains(&"nc: nc-s".to_string()), "{wide:?}");
}

#[test]
fn a_route_call_with_no_rows_types_or_answer_fails() {
    let types = arm("notes row types", "echo fix");
    let similar = arm("notes ptask nc similar", "exit 1");
    for cases in [String::new(), types.clone() + &similar, types] {
        let (mut p, _s) = stubbed(&cases);
        assert!(p.route_ask(&[line("nc", "fix a")]).is_err(), "{cases}");
    }
}
