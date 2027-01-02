//! Each write for one line, against stand-in programs: what it runs, and what it does when the
//! program refuses.

use super::super::stub::{arm, stubbed};
use super::*;
use agent_core::cmd::argv;
use serde_json::json;

const ROW: &str = "echo '  - [ ] fix(a): b <!-- id:nc-1 -->'";

#[test]
fn a_line_is_recorded_with_its_reason_and_the_projects_beside_it() {
    let (mut p, s) = stubbed("");
    p.left("nc", "a line", "too vague");
    p.left_near("outbox", "b line", "unclear", "nc,ar");
    let want = [
        "--action left --from nc --why too vague -- a line",
        "--action left --from outbox --why unclear --near nc,ar -- b line",
    ];
    assert_eq!(s.after("notes ingest record "), want);
    assert_eq!(p.kept, 2);
    p.dry = true;
    p.left("nc", "a line", "too vague");
    assert_eq!((s.calls().len(), p.kept), (2, 3)); // a dry run counts and records nothing
}

#[test]
fn a_moved_line_goes_on_as_the_inbox_now_holds_it() {
    let (mut p, s) = stubbed(&arm(
        "notes outbox move --project nc",
        "echo 'moved to nc'; echo '  line: fix a'",
    ));
    assert_eq!(
        p.move_out("nc", "#p:nc fix a", "fix a", "why", true),
        Ok(())
    );
    assert_eq!((p.moved_raw.as_str(), p.routed), ("fix a", 1));
    // an answer with no `line:` leaves the words as they were
    assert_eq!(p.move_out("ar", "fix b", "fix b", "why", false), Ok(()));
    assert_eq!((p.moved_raw.as_str(), p.routed), ("fix b", 2));
    assert_eq!(
        s.calls()[0],
        "notes outbox move --project nc --why why -- #p:nc fix a"
    );
    p.dry = true;
    assert_eq!(p.move_out("ar", "fix c", "fix c", "why", false), Ok(()));
    assert_eq!((s.calls().len(), p.routed), (2, 3));
}

#[test]
fn a_tagged_line_of_no_project_is_the_callers_and_any_other_refusal_is_recorded() {
    let cases = arm("notes outbox move --project nope", "exit 3")
        + &arm(
            "notes outbox move --project gone",
            "echo 'first' >&2; echo 'no such line' >&2; exit 4",
        );
    let (mut p, s) = stubbed(&cases);
    assert_eq!(
        p.move_out("nope", "x", "x", "why", true),
        Err(EX_NO_PROJECT)
    );
    assert_eq!((p.failed, s.after("notes ingest").len()), (0, 0));
    assert_eq!(p.move_out("nope", "x", "x", "why", false), Err(1));
    assert_eq!(p.move_out("gone", "x", "x", "why", true), Err(1));
    let want = [
        "--action refused --from outbox --why not moved -- x",
        "--action refused --from outbox --why no such line -- x",
    ];
    assert_eq!(s.after("notes ingest record "), want);
    assert_eq!((p.failed, p.routed), (2, 0));
}

#[test]
fn a_filed_line_stands_as_its_new_row_its_twin_or_the_row_it_joined() {
    for (says, given, want) in [
        (ROW, "", "nc-1"),
        ("echo '  twin of open row nc-7'", "", "nc-7"),
        (":", "--dup nc-9 --owner agent", "nc-9"),
        (":", "--owner agent", ""),
    ] {
        let (mut p, s) = stubbed(&arm("notes ptask nc", says));
        assert_eq!(
            p.file_line(
                "nc",
                "fix a",
                "fix a",
                &argv(&given.split_whitespace().collect::<Vec<_>>())
            ),
            0
        );
        assert_eq!((p.filed_id.as_str(), p.filed), (want, 1), "{says} {given}");
        let words = ["notes ptask nc --exact file", given, "-- fix a"];
        assert_eq!(s.calls(), [words.join(" ").replace("  ", " ")]);
    }
    let (mut p, s) = stubbed("");
    p.dry = true;
    assert_eq!(p.file_line("nc", "fix a", "fix a", &[]), 0);
    assert_eq!((p.filed, s.calls().len()), (1, 0));
}

#[test]
fn a_gate_or_door_refusal_is_the_callers_and_any_other_is_recorded() {
    let refused = |code: i32| {
        let says = format!("echo 'one' >&2; echo 'two' >&2; exit {code}");
        let (mut p, s) = stubbed(&arm("notes ptask nc", &says));
        p.filed_id = "nc-old".into();
        let rc = p.file_line("nc", "fix a", "fix a", &[]);
        assert_eq!((p.filed, p.filed_id.as_str()), (0, ""));
        (
            rc,
            p.gate_why.clone(),
            p.door_why.clone(),
            p.failed,
            s.after("notes ingest record "),
        )
    };
    let none = Vec::<String>::new();
    assert_eq!(
        refused(GATE_RC),
        (GATE_RC, "one\ntwo".into(), String::new(), 0, none.clone())
    );
    assert_eq!(
        refused(DOOR_RC),
        (DOOR_RC, String::new(), "two".into(), 0, none)
    );
    let noted = vec!["--action refused --from nc --why two -- fix a".to_string()];
    assert_eq!(refused(9), (1, String::new(), String::new(), 1, noted));
}

/// The pass's board: nc under the profile home.
fn on_nc(p: &mut Pass) {
    p.board_v = json!({"projects": [
        {"project": "ar", "profile": ""}, {"project": "nc", "profile": "home"}]});
}

/// What `agent-queue` was asked after nc filed `raw`, its row carrying `item: it-1`, and the row
/// that stands for it; `had` is the row the item works.
fn item_row(had: &str, drop: &str) -> (Vec<String>, Vec<String>, String) {
    let filed = format!("{ROW}; echo '    item: it-1'");
    let cases = arm("notes ptask nc --exact file", &filed)
        + &arm(
            "agent-queue show it-1 --json",
            &format!("echo '{{\"row\": \"{had}\"}}'"),
        )
        + &arm("notes ptask nc --owner agent drop", drop);
    let (mut p, s) = stubbed(&cases);
    on_nc(&mut p);
    assert_eq!(p.file_line("nc", "fix a", "fix a", &[]), 0);
    let drops = s.after("notes ptask nc --owner agent ");
    (s.after("agent-queue "), drops, p.filed_id.clone())
}

#[test]
fn a_row_filed_for_an_item_is_linked_to_it_unless_the_item_works_another() {
    let show = "show it-1 --json".to_string();
    let link = "link it-1 nc:nc-1 profile=home".to_string();
    for had in ["", "nc:nc-1"] {
        let want = (vec![show.clone(), link.clone()], vec![], "nc-1".to_string());
        assert_eq!(item_row(had, ":"), want, "{had}");
    }
    let drop = |had: &str| {
        vec![format!(
            "drop --why a second story row of item it-1, which works {had} -- nc-1"
        )]
    };
    let shown = vec![show];
    assert_eq!(
        item_row("nc:nc-5", ":"),
        (shown.clone(), drop("nc:nc-5"), "nc-5".into())
    );
    assert_eq!(
        item_row("ar:ar-5", ":"),
        (shown.clone(), drop("ar:ar-5"), String::new())
    );
    // the second copy is still open when its drop failed, so it stands
    assert_eq!(
        item_row("nc:nc-5", "exit 1"),
        (shown, drop("nc:nc-5"), "nc-1".into())
    );
}

#[test]
fn a_session_lines_row_takes_over_the_rows_waiting_on_it() {
    let gated = |raw: &str, board: &str| {
        let (mut p, s) = stubbed(&arm("notes ptask nc", ROW));
        on_nc(&mut p);
        assert_eq!(
            p.file_line(
                "nc",
                raw,
                raw,
                &argv(&board.split_whitespace().collect::<Vec<_>>())
            ),
            0
        );
        s.after("agent-queue outbox-filed ")
    };
    assert_eq!(gated("fix a #from/it-1", ""), ["it-1 nc:nc-1 profile=home"]);
    let blocks = gated("fix a #from/it-1 #why/blocks-work", "");
    assert_eq!(blocks, ["it-1 nc:nc-1 profile=home blocker=yes"]);
    // filed on another board, it is that board's row, and ar names no profile
    assert_eq!(gated("fix a #from/it-1", "--project ar"), ["it-1 ar:nc-1"]);
    assert!(gated("fix a", "").is_empty());
    // no row stands for it, so nothing can wait on one
    let (mut p, s) = stubbed("");
    p.file_line("nc", "fix a #from/it-1", "t", &[]);
    assert!(s.after("agent-queue").is_empty());
}

#[test]
fn a_dropped_session_line_leaves_its_own_sheet() {
    let (mut p, s) = stubbed("");
    assert!(p.drop_session("outbox", "a", "a", "noise"));
    assert!(p.drop_session("nc", "b", "b", "noise"));
    let want = [
        "notes outbox drop --exact --why noise -- a",
        "notes ptask nc --exact inbox drop --why noise -- b",
    ];
    assert_eq!(s.calls(), want);
    p.dry = true;
    assert!(p.drop_session("nc", "c", "c", "noise"));
    assert_eq!((s.calls().len(), p.dropped, p.failed), (2, 3, 0));
}

#[test]
fn a_line_that_would_not_drop_is_recorded_and_not_counted_dropped() {
    let (mut p, s) = stubbed(&arm("notes outbox drop", "exit 1"));
    assert!(!p.drop_session("outbox", "a", "a", "noise"));
    assert_eq!((p.dropped, p.failed), (0, 1));
    let noted = "--action refused --from outbox --why the skip could not be applied -- a";
    assert_eq!(s.after("notes ingest record "), [noted]);
}

#[test]
fn an_idea_notes_will_not_take_is_left_and_a_failed_move_is_a_failure() {
    let idea = |rc: i32| {
        let (mut p, s) = stubbed(&arm(
            "notes outbox idea --project nc -- a",
            &format!("exit {rc}"),
        ));
        on_nc(&mut p);
        let kept = p.keep_idea("outbox", "a", "a", "nc");
        (
            kept,
            p.kept,
            p.failed,
            s.after("notes ingest record --action left").len(),
        )
    };
    assert_eq!(idea(0), (true, 0, 0, 0));
    assert_eq!(idea(2), (false, 1, 0, 1));
    assert_eq!(idea(3), (false, 1, 0, 1));
    assert_eq!(idea(1), (false, 0, 1, 0));
}

#[test]
fn an_improvement_is_written_before_its_line_goes() {
    let (mut p, s) = stubbed("");
    assert!(p.improve_line("outbox", "raw", "text", "nc", "nice"));
    let want = [
        "notes improve nc --why nice -- text",
        "notes outbox drop --exact --why improvement: kept in nc improvements.md -- raw",
    ];
    assert_eq!(s.calls(), want);
    assert_eq!((p.improved, p.failed), (1, 0));
    p.dry = true;
    assert!(p.improve_line("outbox", "raw", "text", "nc", "nice"));
    assert_eq!(s.calls()[2..], ["notes improve nc --check -- text"]);
    assert_eq!(p.improved, 2);
}

#[test]
fn an_improvement_not_written_leaves_its_line() {
    for dry in [true, false] {
        let (mut p, s) = stubbed(&arm("notes improve", "exit 3"));
        p.dry = dry;
        assert!(!p.improve_line("nc", "raw", "text", "nc", "nice"));
        assert_eq!((p.improved, p.kept, p.failed), (0, 1, 0), "{dry}");
        assert!(s.after("notes ptask").is_empty());
    }
    let (mut p, s) = stubbed(&arm("notes improve", "exit 1"));
    assert!(!p.improve_line("nc", "raw", "text", "nc", "nice"));
    assert_eq!((p.improved, p.kept, p.failed), (0, 0, 1));
    assert_eq!(p.whys, ["notes improve failed"]);
    assert_eq!(s.calls().len(), 1);
    // written but still on its sheet: tried again next sweep, so no refusal is recorded
    let (mut p, s) = stubbed(&arm("notes ptask nc --exact inbox drop", "exit 1"));
    assert!(!p.improve_line("nc", "raw", "text", "nc", "nice"));
    assert_eq!(
        (p.improved, p.failed, s.after("notes ingest").len()),
        (0, 1, 0)
    );
}

const ANSWERS: &str = "echo noise; echo INBOX-ANSWER-START; seq 1 40; echo INBOX-ANSWER-END";

#[test]
fn a_look_is_answered_from_the_models_block_and_a_longer_one_keeps_more() {
    for (look, lines, evidence) in [("ask", 12, "8"), ("investigate", 30, "26")] {
        let cases = arm("agentctl-run", ANSWERS) + &arm("notes outbox answer", "cat >\"$d/said\"");
        let (mut p, s) = stubbed(&cases);
        assert_eq!(
            p.ask_line(look, "raw", "why  is\nit red", "text", "more"),
            0
        );
        assert_eq!((p.answered, p.failed), (1, 0));
        assert_eq!(s.lines("said").len(), lines, "{look}");
        let q = s.lines("prompt").join(" ");
        assert!(q.contains(&format!("/ {evidence} / more")), "{q}");
        assert_eq!(s.after("notes "), ["outbox answer -- raw"]);
    }
}

#[test]
fn a_look_with_no_answer_is_recorded_so_it_waits_for_the_person() {
    let asked = |question: &str, cases: &str| {
        let (mut p, s) = stubbed(cases);
        let rc = p.ask_line("ask", "raw", question, "text", "");
        let noted = s.after("notes ingest record --action refused --from outbox --why ");
        (rc, p.answered, p.failed, noted)
    };
    let noted = |why: &str| vec![format!("{why} -- text")];
    assert_eq!(
        asked(" ", ""),
        (1, 0, 1, noted("the #ask line holds no question"))
    );
    let none = noted("the model returned no answer block");
    assert_eq!(
        asked("why", &arm("agentctl-run", "echo hm")),
        (1, 0, 1, none)
    );
    let capped = super::super::capped();
    let (rc, answered, _, why) = asked("why", &arm("agentctl-run", &format!("exit {capped}")));
    let want = noted("the answer call stopped at the per-call cap");
    assert_eq!((rc, answered, why), (capped, 0, want));
    // a failed call, and an answer not written, leave the line for the next sweep
    let (rc, answered, _, why) = asked("why", &arm("agentctl-run", "exit 1"));
    assert_eq!((rc, answered, why.len()), (1, 0, 0));
    let cases = arm("agentctl-run", ANSWERS) + &arm("notes outbox answer", "exit 1");
    assert_eq!(asked("why", &cases), (1, 0, 1, vec![]));
}

#[test]
fn a_which_project_ask_is_recorded_by_its_id() {
    let (mut p, s) = stubbed(&arm("agent-ask post", "echo posted; echo abc123"));
    p.ask_project("fix a", "", "", &argv(&["nc", "ar"]));
    assert_eq!((p.asked, p.kept), (1, 0));
    let noted = "--action asked --from outbox --why abc123 -- fix a";
    assert_eq!(s.after("notes ingest record "), [noted]);
    let post = s.after("agent-ask post ").join("");
    for want in [
        "--project nc ",
        "nc=file it on nc|ar=file it on ar|drop=",
        "--recommend nc ",
    ] {
        assert!(post.contains(want), "{want} in {post}");
    }
}

#[test]
fn a_which_project_ask_that_did_not_post_leaves_the_line_and_the_cap_defers_it() {
    for says in ["echo abc123; exit 1", ":"] {
        let (mut p, s) = stubbed(&arm("agent-ask post", says));
        p.ask_project("fix a", "", "", &argv(&["nc", "ar"]));
        assert_eq!((p.asked, p.kept), (0, 1), "{says}");
        assert_eq!(s.after("notes ingest record --action left").len(), 1);
    }
    let (mut p, s) = stubbed(&arm("agent-ask post", "echo abc123"));
    p.asked = ASK_PROJECT_MAX - 1;
    p.ask_project("the last", "", "", &argv(&["nc"]));
    p.ask_project("one over", "", "", &argv(&["nc"]));
    assert_eq!((p.asked, p.kept), (ASK_PROJECT_MAX, 1));
    assert!(p.deferred.contains("one over") && !p.deferred.contains("the last"));
    assert_eq!(s.after("agent-ask post").len(), 1);
}

#[test]
fn an_answer_by_id_joins_its_row_and_closes_only_a_decision() {
    let board = json!({"rows": [
        {"id": "nc-1", "project": "nc", "owner": "human", "type": "decide"},
        {"id": "nc-2", "project": "nc", "owner": "agent", "type": "decide"},
        {"id": "nc-3", "project": "nc", "owner": "agent", "type": "fix"},
        {"id": "nc-4", "project": "nc", "owner": null, "type": "fix"}]});
    let done = |id: &str| {
        let (mut p, s) = stubbed("");
        assert!(p.answer(id, "raw", "text", &board));
        let calls = s.calls();
        let closes = calls.iter().filter(|c| c.contains(" done "));
        let closes: Vec<String> = closes.cloned().collect();
        (s.after("notes ptask nc --exact file "), closes, p.kept)
    };
    let proof = format!("--proof ingest:{}", day::text(day::today()));
    let joined = |id: &str, lane: &str| {
        vec![format!(
            "--dup {id} --owner {lane} --why id answer: {id} -- raw"
        )]
    };
    let close = |words: &str| vec![format!("notes ptask nc {words} {proof}")];
    assert_eq!(
        done("nc-1"),
        (joined("nc-1", "human"), close("done nc-1"), 0)
    );
    let agent = close("--owner agent done nc-2");
    assert_eq!(done("nc-2"), (joined("nc-2", "agent"), agent, 0));
    assert_eq!(done("nc-3"), (joined("nc-3", "agent"), vec![], 0));
    // a line of no lane, or no row: left where it is
    assert_eq!(done("nc-4"), (vec![], vec![], 1));
    assert_eq!(done("nc-9"), (vec![], vec![], 1));
}

#[test]
fn a_lines_likely_twins_are_the_closest_rows_first() {
    let rows = "printf 'nc-1\\t40\\tfix a #owner/agent \\nnc-2\\t90\\tfix b\\n-\\t99\\tfix c\\n'";
    let (p, s) = stubbed(&(arm("notes ptask nc similar", rows) + &arm("notes ptask ar", "exit 1")));
    let want = [
        "3\tnc-2\t90\thuman\tfix b",
        "3\tnc-1\t40\tagent\tfix a #owner/agent ",
    ];
    assert_eq!(
        p.similar_rows(3, "nc", "fix"),
        Some(want.map(String::from).to_vec())
    );
    assert_eq!(s.calls(), ["notes ptask nc similar --top 10 -- fix"]);
    assert_eq!(p.similar_rows(3, "ar", "fix"), None);
}

#[test]
fn no_row_types_is_a_failed_read_never_any_type() {
    let types = |says: &str| {
        let (mut p, _s) = stubbed(&arm("notes row types", says));
        (p.row_types(), p.whys.len())
    };
    assert_eq!(types("echo 'fix feat'"), (Some("fix feat".into()), 0));
    assert_eq!(types("echo ' '"), (None, 1));
    assert_eq!(types("echo fix; exit 1"), (None, 1));
}

#[test]
fn a_line_is_on_the_project_of_the_asks_it_names_when_they_agree() {
    let (p, s) = stubbed("");
    for (project, id) in [("nc", "abc123"), ("nc", "abc124"), ("ar", "xyz789")] {
        let dir = s.dir.join("asks").join(project);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.md")), "question: q\n").unwrap();
    }
    let of = |text: &str| ask_project_of(&p.env.ask_root, text);
    assert_eq!(of("answer (abc123): yes").as_deref(), Some("nc"));
    assert_eq!(of("abc123 and abc124").as_deref(), Some("nc"));
    assert_eq!(of("abc123 and xyz789"), None);
    assert_eq!(of("nobody asked abc999"), None);
    assert_eq!(of("x-abc123"), None); // a word that only holds one
}

/// A runner with a pending ask under its own name reads as blocked on it.
#[test]
fn an_ask_names_its_poster_and_never_the_runner() {
    let (p, s) = stubbed("");
    p.post_ask("nc", "a=b", "a", "why", "context", "q?");
    let want = "post --kind approval --project nc --options a=b --recommend a --why why --context context --agent inbox-triage-ask --resume run:notes inbox-triage --answer -- q?";
    assert_eq!(s.after("agent-ask "), [want]);
    assert_ne!(ASKER, super::super::NAME);
}
