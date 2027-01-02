//! The steps of a sweep, against stand-in programs: what each reads and writes, which failures
//! fail the pass, and when a sweep goes round again or waits.

use super::super::stub::{arm, stubbed, Stubs};
use super::*;
use serde_json::json;

const NC: &str =
    r#"echo '{"projects":[{"project":"nc","inbox":1},{"project":"ar","inbox":0}],"rows":[]}'"#;

/// A whole pass's reads: the outbox's lines, the board and nc's one typed line.
fn reads(outbox: &str) -> String {
    arm("notes outbox list --json", &format!("echo '{outbox}'"))
        + &arm("notes board --json", NC)
        + &arm(
            "notes ptask nc inbox --json",
            r#"echo '[{"raw":"- fix(a): b #size/s","text":"fix(a): b #size/s","typed":true}]'"#,
        )
}

/// `cases` with the arm of `call` put first, so it answers in place of a later one.
fn but(call: &str, body: &str, cases: &str) -> String {
    arm(call, body) + cases
}

fn says(s: &Stubs, head: &str) -> usize {
    s.after(head).len()
}

#[test]
fn a_pass_moves_the_tagged_line_and_files_the_typed_one() {
    let (mut p, s) = stubbed(&reads(
        r#"[{"raw":"- #p:ar one","text":"one","project":"ar"}]"#,
    ));
    assert!(p.pass());
    assert_eq!(
        s.after("notes outbox move "),
        ["--project ar --why #p: tag -- - #p:ar one"]
    );
    let filed = s.after("notes ptask nc --exact file ");
    assert!(
        filed.len() == 1 && filed[0].ends_with("-- - fix(a): b #size/s"),
        "{filed:?}"
    );
    assert_eq!((p.routed, p.filed, p.failed), (1, 1, 0));
    assert_eq!(says(&s, "agentctl-run"), 0); // neither needs the model
    assert_eq!(s.after("agentctl report "), ["--name inbox-triage item=nc"]);
}

#[test]
fn a_pass_over_one_project_reads_no_other_sheet() {
    let (mut p, s) = stubbed(&reads(
        r#"[{"raw":"- #p:ar one","text":"one","project":"ar"}]"#,
    ));
    p.only = "ar".into();
    assert!(p.pass());
    assert_eq!((p.routed, p.filed), (1, 0));
    assert_eq!(says(&s, "notes ptask nc"), 0);
    assert_eq!(says(&s, "notes outbox split"), 0);
}

#[test]
fn a_pass_stops_or_fails_on_each_read_that_fails() {
    for (call, filed) in [
        ("notes outbox list", 0),
        ("notes projects --switches", 0),
        ("notes board", 0),
        ("notes ptask nc inbox", 0),
        ("notes outbox split", 1),
        ("notes ptask ar split", 1),
    ] {
        let (mut p, _s) = stubbed(&but(call, "exit 1", &reads("[]")));
        assert!(!p.pass(), "{call}");
        assert!(p.filed == filed && !p.whys.is_empty(), "{call}");
    }
}

#[test]
fn every_sheet_is_split_even_one_the_board_counts_empty() {
    let (mut p, s) = stubbed(&arm("notes board --json", NC));
    assert!(p.split_waiting());
    let want = [
        "notes outbox split",
        "notes board --json",
        "notes ptask ar split",
        "notes ptask nc split",
    ];
    assert_eq!(s.calls(), want);
    p.only = "nc".into();
    assert!(p.split_waiting());
    assert_eq!(
        s.calls()[4..],
        ["notes board --json", "notes ptask nc split"]
    );
    p.dry = true;
    assert!(p.split_waiting());
    assert_eq!(s.calls().len(), 6);
}

#[test]
fn an_inbox_switched_off_is_not_read() {
    let (mut p, s) = stubbed(&reads("[]"));
    p.board_v = json!({"projects": [
        {"project": "nc", "inbox": 1}, {"project": "off", "inbox": 2}, {"project": "ar", "inbox": 0}]});
    p.off.insert("off".into());
    let mut all = Vec::new();
    assert!(p.inbox_lines(&mut all));
    let from: Vec<&str> = all.iter().map(|l| l.from.as_str()).collect();
    assert_eq!((from, says(&s, "notes ptask")), (vec!["nc"], 1));
    p.only = "ar".into();
    assert!(p.inbox_lines(&mut all));
    assert_eq!(all.len(), 1);
}

fn look(words: &str) -> Value {
    json!({"raw": words, "text": words, "look": "ask", "question": words})
}

const ANSWER: &str = "echo INBOX-ANSWER-START; echo yes; echo INBOX-ANSWER-END";

#[test]
fn each_fresh_look_is_answered_and_none_is_work_for_the_model() {
    let (mut p, s) = stubbed(&arm("agentctl-run", ANSWER));
    let mut seen = Seen::default();
    seen.seen.insert("outbox\told".into());
    let mut ob = vec![look("old"), look("new"), json!({"raw": "w", "text": "w"})];
    assert!(p.outbox_direct(&mut ob, &seen, &mut Vec::new()));
    assert_eq!(s.after("notes outbox answer "), ["-- new"]);
    assert_eq!(ob, [json!({"raw": "w", "text": "w"})]);
    // a run over one project answers nobody's question
    p.only = "nc".into();
    assert!(p.outbox_direct(&mut vec![look("newer")], &seen, &mut Vec::new()));
    assert_eq!(p.answered, 1);
}

#[test]
fn a_failed_look_fails_the_pass_and_a_budget_stop_only_ends_the_looks() {
    let looks = |rc: i32| {
        let (mut p, s) = stubbed(&arm("agentctl-run", &format!("exit {rc}")));
        let ok = p.answer_looks(&[look("a"), look("b")], &Seen::default());
        (ok, says(&s, "agentctl-run"))
    };
    assert_eq!(looks(1), (false, 2));
    assert_eq!(looks(fleet_base::EX_TEMPFAIL), (true, 1));
}

#[test]
fn a_copy_of_an_items_story_leaves_before_its_tag_moves_it() {
    let verify = "#from/s1 check(epics): verify ar-4819 the cards #of/ar-4819";
    let ob = |project: &str| {
        let line = json!({"raw": verify, "text": verify, "project": project});
        vec![line, json!({"raw": "w", "text": "w", "project": "ar"})]
    };
    let (mut p, s) = stubbed("");
    let mut lines = ob("ar");
    assert!(p.drop_item_copies(&mut lines, &Seen::default()));
    assert_eq!(
        (lines.len(), p.dropped, says(&s, "notes outbox drop")),
        (1, 1, 1)
    );
    p.only = "ar".into();
    let mut lines = ob("nc");
    assert!(p.drop_item_copies(&mut lines, &Seen::default()));
    assert_eq!((lines.len(), p.dropped), (2, 1));
    // a drop that failed holds the line out of the pass and fails it
    let (mut p, _s) = stubbed(&arm("notes outbox drop", "exit 1"));
    let mut lines = ob("ar");
    assert!(!p.drop_item_copies(&mut lines, &Seen::default()));
    assert_eq!(lines.len(), 1);
}

#[test]
fn a_tag_that_names_no_project_goes_to_the_model_as_a_hint() {
    let cases = arm("notes outbox move --project nope", "exit 3")
        + &arm("notes outbox move --project bad", "exit 1");
    let (mut p, _s) = stubbed(&cases);
    let line = |p: &str| json!({"raw": format!("raw {p}"), "text": p, "project": p});
    let mut missed = Vec::new();
    assert!(p.move_tagged(
        &[line("nope"), line("nc"), line("")],
        &Seen::default(),
        &mut missed
    ));
    assert_eq!(
        (missed.as_slice(), p.routed),
        (["raw nope".to_string()].as_slice(), 1)
    );
    assert!(!p.move_tagged(&[line("bad"), line("ar")], &Seen::default(), &mut missed));
    assert_eq!((missed.len(), p.routed), (1, 2)); // the rest still move
    p.only = "nc".into();
    assert!(p.move_tagged(&[line("ar")], &Seen::default(), &mut missed));
    assert_eq!(p.routed, 2);
}

#[test]
fn a_line_naming_an_ask_goes_to_that_asks_project() {
    let (mut p, s) = stubbed(&arm("notes outbox move --project bad", "exit 1"));
    for (project, id) in [("nc", "abc123"), ("bad", "bad123")] {
        let dir = s.dir.join("asks").join(project);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.md")), "question: q\n").unwrap();
    }
    let line = |t: &str| json!({"raw": t, "text": t, "project": null});
    let stay = [
        "no ask",
        "nc-1: abc123 yes",
        "#from/s1 abc123",
        "waits abc123",
    ];
    let mut ob: Vec<Value> = stay.iter().map(|t| line(t)).collect();
    ob.push(line("answer abc123"));
    ob.push(json!({"raw": "t", "text": "tagged abc123", "project": "ar"}));
    let asked = HashSet::from(["waits abc123".to_string()]);
    assert!(p.asks_out(&mut ob, &Seen::default(), &[], &asked));
    assert_eq!(
        s.after("notes outbox move "),
        ["--project nc --why names an ask on nc -- answer abc123"]
    );
    assert_eq!(ob.len(), 5);
    let mut ob = vec![line("answer bad123")];
    assert!(!p.asks_out(&mut ob, &Seen::default(), &[], &asked));
    assert_eq!(ob.len(), 1);
    p.only = "ar".into();
    assert!(p.asks_out(&mut vec![line("abc123")], &Seen::default(), &[], &asked));
    assert_eq!(says(&s, "notes outbox move"), 2);
}

#[test]
fn an_answer_by_id_needs_no_model_and_an_asked_line_waits() {
    let (mut p, s) = stubbed("");
    p.board_v = json!({"rows": [{"id": "nc-1", "project": "nc", "owner": "agent", "type": "fix"}]});
    let line =
        |t: &str, project: Value| json!({"raw": t, "text": t, "project": project, "typed": true});
    let ob = [
        line("nc-1: yes", Value::Null),
        line("waits", Value::Null),
        line("free", Value::Null),
        line("hinted", json!("nope")),
        line("tagged", json!("nc")),
    ];
    let mut seen = Seen::default();
    seen.near
        .insert("free".into(), vec!["nc".into(), "ar".into(), "nc".into()]);
    let asked = HashSet::from(["waits".to_string()]);
    let mut all = Vec::new();
    assert!(p.outbox_lines(&ob, &seen, &["hinted".into()], &asked, &mut all));
    assert_eq!(s.after("notes ptask nc --exact file --dup nc-1 ").len(), 1);
    let got: Vec<(&str, &str)> = all
        .iter()
        .map(|l| (l.text.as_str(), l.hint.as_str()))
        .collect();
    assert_eq!(got, [("free", ""), ("hinted", "nope")]);
    assert_eq!(all[0].near, ["ar", "nc"]);
    assert!(all.iter().all(|l| !l.typed)); // no board yet, so the model picks one
    let (mut p2, _s2) = stubbed(&arm("notes outbox move", "exit 1"));
    p2.board_v = p.board_v.clone();
    assert!(!p2.outbox_lines(&ob[..1], &seen, &[], &asked, &mut all));
}

#[test]
fn lines_past_the_batch_wait_for_another_pass() {
    let over = |max: i64, n: usize| {
        let (mut p, _s) = stubbed("");
        p.max = max;
        let line = Line {
            from: "nc".into(),
            text: "x".into(),
            ..Default::default()
        };
        p.route_some(&vec![line; n]);
        p.over
    };
    assert_eq!((over(1, 2), over(2, 2), over(8, 0)), (true, false, false));
    let (mut p, s) = stubbed("");
    assert!(p.route_some(&[]));
    assert!(s.calls().is_empty());
}

#[test]
fn a_watch_waits_on_either_runners_hold_and_a_check_that_breaks_does_not_hold_it() {
    let held = |cases: &str| {
        let (p, _s) = stubbed(cases);
        p.runners_held()
    };
    let host = format!("runners.{}", agent_core::host::short_name());
    assert_eq!(held(""), None);
    assert_eq!(
        held(&arm("agent-hold check runners ", "exit 1")),
        Some("runners".into())
    );
    let on_host = arm(&format!("agent-hold check {host} --no-caller"), "exit 1");
    assert_eq!(held(&on_host), Some(host));
    assert_eq!(held(&arm("agent-hold check", "exit 2")), None);
    let (mut p, s) = stubbed(&arm("agent-hold check", "exit 1"));
    assert_eq!(p.sweep(true), 0);
    assert_eq!((says(&s, "agent-hold"), says(&s, "notes")), (1, 0));
}

#[test]
fn a_hold_ends_at_its_until() {
    let (_p, s) = stubbed("");
    let file = s.dir.join("hold");
    assert_eq!(until_in(&file), None);
    std::fs::write(&file, "why: load\n").unwrap();
    assert_eq!(until_in(&file), None);
    std::fs::write(&file, "why: load\nuntil: 1970-01-01T00:01:00Z\n").unwrap();
    assert_eq!(until_in(&file), Some(60));
}

/// The passes one run makes over quiet sheets; `moves` has each pass change the inbox flag.
fn passes(moves: bool, dry: bool) -> usize {
    let body = if moves { "echo x >>\"$d/flag\"" } else { ":" };
    let (mut p, s) = stubbed(&but("notes projects --switches", body, &reads("[]")));
    (p.flag, p.dry) = (s.dir.join("flag"), dry);
    assert!(p.passes());
    says(&s, "notes projects --switches")
}

#[test]
fn a_sweep_goes_round_while_an_inbox_changes_and_no_further() {
    assert_eq!(passes(false, false), 1);
    assert_eq!(passes(true, false), PASSES as usize);
    assert_eq!(passes(true, true), 1);
}

#[test]
fn a_dry_sweep_counts_from_zero_and_says_whether_it_failed() {
    let (mut p, s) = stubbed(&reads("[]"));
    (p.dry, p.filed, p.capped) = (true, 9, true);
    assert_eq!(p.sweep(false), 0);
    assert!(
        p.summary.contains("filed 1, left 0, refused 0"),
        "{}",
        p.summary
    );
    assert_eq!(says(&s, "agent-hold"), 0); // only a watch waits on the hold
    let (mut p, _s) = stubbed(&but("notes outbox list", "exit 1", &reads("[]")));
    p.dry = true;
    assert_eq!(p.sweep(false), 1);
}

#[test]
fn a_new_sweep_keeps_the_runs_settings_and_drops_the_last_ones_state() {
    let (mut p, s) = stubbed("");
    (p.exe, p.flag, p.board_flag, p.outbox) = ("e".into(), "f".into(), "b".into(), "o".into());
    (p.vague_days, p.reason_list, p.dry, p.only) = (3, Some(Vec::new()), true, "nc".into());
    (p.apply, p.only_hashes) = (true, vec!["h".to_string()]);
    (p.filed, p.capped, p.over, p.budget_stop) = (4, true, true, true);
    p.whys.push("old".into());
    p.reset();
    let path = |f: &str| std::path::PathBuf::from(f);
    assert_eq!(
        [&p.exe, &p.flag, &p.board_flag, &p.outbox],
        [&path("e"), &path("f"), &path("b"), &path("o")]
    );
    assert_eq!([&p.bin, &p.prompts], [&s.dir, &s.dir]);
    assert_eq!(p.record, s.dir.join("ingest.jsonl"));
    assert_eq!(
        (&p.env.state_dir, &p.env.ask_root),
        (&s.dir.join("state"), &s.dir.join("asks"))
    );
    assert_eq!((p.max, p.cmd.len(), p.vague_days), (8, 1, 3));
    assert!(p.reason_list.is_some() && p.dry && p.only == "nc" && p.apply);
    assert_eq!(p.only_hashes, ["h"]);
    assert_eq!(
        (p.filed, p.capped, p.over, p.budget_stop, p.whys.len()),
        (0, false, false, false, 0)
    );
}

/// `--answer abc123` of a which-project ask about the line `one`, which the human answered
/// `words`: its exit, and the calls that are no read.
fn answered(words: &str, more: &str) -> (i32, Vec<String>) {
    let cases = more.to_string()
        + &arm("agent-ask show", &format!("echo 'answer: {words}'"))
        + &reads(r#"[{"raw":"- two","text":"two"},{"raw":"- one","text":"one"}]"#);
    let (mut p, s) = stubbed(&cases);
    let at = "2020-01-01T00:00:00Z";
    s.record(&[
        [at, "asked", "outbox", "", "one", "abc123"],
        [at, "asked", "outbox", "", "two", "abc999"],
    ]);
    let rc = p.answer_ask("abc123");
    let wrote = s
        .calls()
        .into_iter()
        .filter(|c| !c.contains("--json") && !c.contains("show"));
    (rc, wrote.collect())
}

#[test]
fn an_answer_moves_its_line_drops_it_or_leaves_it_with_why() {
    let one = |c: &str| vec![c.to_string()];
    let moved = one("notes outbox move --project nc --why ask answer: abc123 -- - one");
    assert_eq!(answered("nc", ""), (0, moved.clone()));
    let dropped = one("notes outbox drop --exact --why not-work, ask abc123 -- - one");
    assert_eq!(answered("drop it", ""), (0, dropped.clone()));
    let left = "notes ingest record --action left --from outbox --why the answer 'zz' names no project; tag it #p:<project> -- one";
    assert_eq!(answered("zz", ""), (0, one(left)));
    assert_eq!(answered("", ""), (1, vec![]));
    // a write that fails fails the answer, so ask-resume tries it again
    let (rc, calls) = answered("nc", &arm("notes outbox move", "exit 1"));
    assert_eq!((rc, calls[..1].to_vec()), (1, moved));
    let (rc, calls) = answered("drop", &arm("notes outbox drop", "exit 1"));
    assert_eq!((rc, calls[..1].to_vec(), calls.len()), (1, dropped, 2));
}

#[test]
fn an_answer_whose_line_left_the_outbox_is_done_and_one_about_no_line_fails() {
    assert_eq!(
        answered("nc", &arm("notes outbox list", "echo '[]'")),
        (0, vec![])
    );
    // an outbox that does not read says nothing about the line, so the answer is tried again
    assert_eq!(
        answered("nc", &arm("notes outbox list", "exit 1")),
        (1, vec![])
    );
    let (mut p, s) = stubbed(&arm("agent-ask show", "echo 'answer: nc'"));
    assert_eq!((p.answer_ask("abc123"), s.calls().len()), (1, 1));
    // a vague ask's answer settles its own lines
    s.record(&[[
        "2020-01-01T00:00:00Z",
        "asked",
        "outbox",
        "vague",
        "one",
        "abc123",
    ]]);
    assert_eq!(p.answer_ask("abc123"), 1); // its outbox does not read
    assert_eq!(p.whys, ["outbox: cannot read its lines"]);
}

#[test]
fn a_drop_answered_in_a_dry_run_writes_nothing() {
    let (mut p, s) = stubbed("");
    p.dry = true;
    assert_eq!(p.drop_answered("abc123", "- one", "one"), 0);
    assert!(s.calls().is_empty());
}

#[test]
fn the_inboxes_switched_off_are_known_only_when_the_switches_read() {
    let (mut p, _s) = stubbed(&arm(
        "notes projects --switches",
        "printf 'nc\\tinbox\\toff\\n'",
    ));
    assert_eq!(p.inbox_off(), Some(HashSet::from(["nc".to_string()])));
    let (mut p, _s) = stubbed(&arm("notes projects --switches", "exit 1"));
    assert_eq!(p.inbox_off(), None);
}
