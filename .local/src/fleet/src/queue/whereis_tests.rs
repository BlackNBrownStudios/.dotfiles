use super::*;
use fleet_base::test_util::Scratch;

/// A plan file of `lines` under `s`, by the path an add reads it at.
fn plan_file(s: &Scratch, lines: &str) -> String {
    let f = s.0.join("plan.md");
    std::fs::write(&f, format!("# a plan\n\n## Phases\n\n{lines}")).unwrap();
    planscan::realpath_m(&f.display().to_string())
}

/// An open agent row `id` with `tags` and `details`.
fn row(id: &str, tags: &[&str], details: Vec<String>) -> Value {
    Value::obj(vec![
        ("id", Value::Str(id.into())),
        ("state", Value::Str("open".into())),
        ("project", Value::Str("agame".into())),
        ("owner", Value::Str("agent".into())),
        ("text", Value::Str(format!("the task of {id}"))),
        (
            "tags",
            Value::Arr(tags.iter().map(|t| Value::Str((*t).into())).collect()),
        ),
        (
            "details",
            Value::Arr(details.into_iter().map(Value::Str).collect()),
        ),
    ])
}

fn board(rows: Vec<Value>) -> Value {
    Value::obj(vec![
        ("rows", Value::Arr(rows)),
        ("done", Value::Arr(vec![])),
    ])
}

/// The detail lines an add writes for plan item `i` of `planf`.
fn filed(planf: &str, i: usize) -> Vec<String> {
    planrun::items(planf).unwrap().0[i]
        .task()
        .lines()
        .map(str::to_string)
        .collect()
}

fn no_gates(ids: Vec<String>) -> Vec<(String, (State, String))> {
    ids.into_iter()
        .map(|id| (id, (State::Clear, String::new())))
        .collect()
}

fn run(s: &Scratch, b: Option<&Value>, targets: &[&str], gates: Gates) -> Report {
    let w = World::new(b, &s.0);
    let t: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
    report(&w, &t, Vec::new(), gates)
}

#[test]
fn a_plan_filed_as_its_lines_say_is_on_the_board_with_nothing_wrong() {
    let s = Scratch::new("whereis-clean");
    let planf = plan_file(&s, "- [ ] P1 build the thing <!-- row:ar-9 -->\n");
    let b = board(vec![row("ar-9", &[], filed(&planf, 0))]);
    let r = run(&s, Some(&b), &[&planf], &no_gates);
    assert!(!r.bad(), "{}", r.text());
    assert_eq!(r.tasks.len(), 1);
    assert_eq!(r.tasks[0].place, "on the board");
    assert_eq!(r.tasks[0].id, "ar-9");
    assert_eq!(r.tasks[0].note, "dispatch takes it next");
}

#[test]
fn an_open_phase_with_no_row_and_no_item_is_wrong() {
    let s = Scratch::new("whereis-missing");
    let planf = plan_file(&s, "- [ ] P1 build the thing\n");
    let r = run(&s, Some(&board(vec![])), &[&planf], &no_gates);
    assert!(r.bad());
    assert_eq!(r.tasks[0].place, "not filed");
    assert!(
        r.text().contains("  wrong: phase 1 has no row and no item"),
        "{}",
        r.text()
    );
}

#[test]
fn a_phase_that_waits_on_a_deferred_one_is_wrong_and_the_rest_still_read() {
    let s = Scratch::new("whereis-deferred");
    let planf = plan_file(
        &s,
        "- [-] P1 later: deferred, ar-1\n- [ ] P2 the next one (after 1; needs its parser)\n- [ ] P3 apart <!-- row:ar-9 -->\n",
    );
    let b = board(vec![row("ar-9", &[], filed(&planf, 0))]);
    let r = run(&s, Some(&b), &[&planf], &no_gates);
    assert_eq!(r.tasks.len(), 1, "{r:?}");
    assert!(r.tasks[0].wrong.is_empty(), "{r:?}");
    assert_eq!(r.wrong.len(), 1, "{r:?}");
    assert!(r.wrong[0].contains(" waits on phase "), "{r:?}");
}

#[test]
fn a_row_mark_naming_no_row_is_wrong() {
    let s = Scratch::new("whereis-mark");
    let planf = plan_file(&s, "- [ ] P1 build the thing <!-- row:ar-404 -->\n");
    let r = run(&s, Some(&board(vec![])), &[&planf], &no_gates);
    assert!(r.bad());
    assert!(
        r.text()
            .contains("phase 1's line names row ar-404, which no board holds"),
        "{}",
        r.text()
    );
}

#[test]
fn a_gate_on_a_row_that_does_not_exist_is_wrong() {
    let s = Scratch::new("whereis-dead");
    let b = board(vec![row("ar-5", &["after/ar-404"], vec![])]);
    let dead = |ids: Vec<String>| {
        ids.into_iter()
            .map(|id| {
                let why = format!("no such row {}", id.trim_start_matches("after/"));
                (id, (State::Dead, why))
            })
            .collect()
    };
    let r = run(&s, Some(&b), &["ar-5"], &dead);
    assert!(r.bad());
    assert!(
        r.text()
            .contains("  wrong: gate #after/ar-404 never clears: no such row ar-404"),
        "{}",
        r.text()
    );
}

#[test]
fn a_pending_gate_is_what_the_row_waits_for_and_no_fault() {
    let s = Scratch::new("whereis-pending");
    let b = board(vec![row("ar-5", &["after/ar-4"], vec![])]);
    let pending = |ids: Vec<String>| {
        ids.into_iter()
            .map(|id| (id, (State::Pending, "ar-4 (open)".to_string())))
            .collect()
    };
    let r = run(&s, Some(&b), &["ar-5"], &pending);
    assert!(!r.bad(), "{}", r.text());
    assert_eq!(r.tasks[0].note, "waits on ar-4 (open)");
}

#[test]
fn an_ask_gate_is_looked_up_by_the_id_as_written() {
    let s = Scratch::new("whereis-ask-case");
    // As the feed gives a row: `tags` lowercased, `tags_cased` as written.
    let mut r5 = row("ar-5", &["ask/beuzwe/land/close"], vec![]);
    r5.put(
        "tags_cased",
        Value::Arr(vec![Value::Str("ask/bEuzWE/land/close".into())]),
    );
    let asks = |ids: Vec<String>| {
        ids.into_iter()
            .map(|id| {
                let st = if id == "ask/bEuzWE/land/close" {
                    (State::Pending, "the answer to ask bEuzWE".to_string())
                } else {
                    (State::Dead, "no agent-ask has that id".to_string())
                };
                (id, st)
            })
            .collect()
    };
    let r = run(&s, Some(&board(vec![r5])), &["ar-5"], &asks);
    assert!(!r.bad(), "{}", r.text());
    assert_eq!(r.tasks[0].note, "waits on the answer to ask bEuzWE");
}

#[test]
fn a_cleared_gate_of_any_kind_holds_nothing() {
    let s = Scratch::new("whereis-cleared");
    let b = board(vec![row(
        "ar-5",
        &["pr/o/r/12", "at/2026-01-01T00:00"],
        vec![],
    )]);
    let r = run(&s, Some(&b), &["ar-5"], &no_gates);
    assert!(!r.bad(), "{}", r.text());
    assert_eq!(r.tasks[0].note, "dispatch takes it next");
}

#[test]
fn a_row_whose_goal_is_an_old_plan_line_is_wrong() {
    let s = Scratch::new("whereis-goal");
    let planf = plan_file(&s, "- [ ] P1 the 12 functions <!-- row:ar-9 -->\n");
    let old = filed(&planf, 0);
    let planf = plan_file(
        &s,
        "- [ ] P1 the 5 functions, each with its test <!-- row:ar-9 -->\n",
    );
    let r = run(
        &s,
        Some(&board(vec![row("ar-9", &[], old)])),
        &[&planf],
        &no_gates,
    );
    assert!(r.bad());
    assert!(
        r.text().contains("its goal is an old plan line"),
        "{}",
        r.text()
    );
}

#[test]
fn an_after_with_no_gate_on_the_row_is_wrong() {
    let s = Scratch::new("whereis-after");
    let planf = plan_file(
        &s,
        "- [ ] P1 build the thing <!-- row:ar-1 -->\n- [ ] P2 (after 1; needs the thing) use the thing <!-- row:ar-2 -->\n",
    );
    let b = board(vec![
        row("ar-1", &[], filed(&planf, 0)),
        row("ar-2", &[], filed(&planf, 1)),
    ]);
    let r = run(&s, Some(&b), &[&planf], &no_gates);
    assert!(r.bad());
    assert!(
        r.text()
            .contains("waits on phase 1, but the row has no #after/ar-1"),
        "{}",
        r.text()
    );
    let b = board(vec![
        row("ar-1", &[], filed(&planf, 0)),
        row("ar-2", &["after/ar-1"], filed(&planf, 1)),
    ]);
    assert!(!run(&s, Some(&b), &[&planf], &no_gates).bad());
}

#[test]
fn a_row_the_ready_check_refuses_is_wrong() {
    let s = Scratch::new("whereis-unready");
    let mut r9 = row("ar-9", &[], vec![]);
    r9.put(
        "unready",
        Value::Arr(vec![Value::Str("#size/l: split it".into())]),
    );
    let r = run(&s, Some(&board(vec![r9])), &["ar-9"], &no_gates);
    assert!(r.bad());
    assert!(
        r.text()
            .contains("the board's ready check refuses it: #size/l: split it"),
        "{}",
        r.text()
    );
}

#[test]
fn a_name_that_is_nothing_and_an_unread_board_are_faults() {
    let s = Scratch::new("whereis-nothing");
    let r = run(&s, Some(&board(vec![])), &["no-such-thing"], &no_gates);
    assert!(r.bad());
    assert!(r
        .text()
        .contains("wrong: no-such-thing is no plan, board row or queue item"));
    assert!(run(&s, None, &[], &no_gates).bad());
}

#[test]
fn a_session_filed_its_items_rows_and_outbox_lines() {
    let log = [
        r#"{"stage":"queue","action":"item-added","item":"my-item","session_id":"me"}"#,
        r#"{"stage":"backlog","action":"added","id":"ar-7","key":"k1","session_id":"me"}"#,
        r#"{"stage":"intake","action":"added","from":"outbox","key":"k2","text":"a later fix","session_id":"me"}"#,
        r#"{"stage":"backlog","action":"added","id":"ar-8","key":"k2","session_id":"triage"}"#,
        r#"{"stage":"intake","action":"added","from":"outbox","key":"k3","text":"waits for triage","session_id":"me"}"#,
        r#"{"stage":"queue","action":"item-added","item":"theirs","session_id":"other"}"#,
        r#"{"stage":"queue","action":"item-added","item":"my-item","session_id":"me"}"#,
    ]
    .join("\n");
    let (names, inbox) = session_targets(&log, "me");
    assert_eq!(names, ["my-item", "ar-7", "ar-8"]);
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].place, "in the inbox");
    assert_eq!(inbox[0].title, "waits for triage");
}

#[test]
fn a_stop_check_reads_the_plans_behind_what_was_filed_and_each_fault_once() {
    let s = Scratch::new("whereis-check");
    let planf = plan_file(
        &s,
        "- [ ] P1 the parser <!-- row:ar-1 -->\n- [ ] P2 (after 1; needs its parser) the writer <!-- row:ar-2 -->\n",
    );
    let names = |n: &[&str]| n.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let clean = board(vec![
        row("ar-1", &[], filed(&planf, 0)),
        row("ar-2", &["after/ar-1"], filed(&planf, 1)),
    ]);
    let w = World::new(Some(&clean), &s.0);
    let got = check(&w, &names(&["ar-1", "ar-gone"]), &no_gates);
    assert_eq!(got.plans, [planf.as_str()]);
    assert_eq!(got.wrong, [""; 0], "a name nothing holds is no fault");
    assert_eq!(got.stale, [""; 0]);

    let mut r1 = row("ar-1", &[], filed(&planf, 0));
    r1.put("unready", Value::Arr(vec![Value::Str("no size".into())]));
    let bad = board(vec![r1, row("ar-2", &[], filed(&planf, 1))]);
    let w = World::new(Some(&bad), &s.0);
    let got = check(&w, &names(&["ar-1"]), &no_gates);
    assert_eq!(got.wrong.len(), 2, "{:?}", got.wrong);
    assert!(got.wrong[0].starts_with("ar-1 ") && got.wrong[0].ends_with("no size"));
    assert!(got.wrong[1].contains("the row has no #after/ar-1"));

    let edited = std::fs::read_to_string(&planf)
        .unwrap()
        .replace("the parser <", "the new parser <");
    std::fs::write(&planf, edited).unwrap();
    let w = World::new(Some(&clean), &s.0);
    let got = check(&w, &names(&["ar-1"]), &no_gates);
    assert_eq!(got.stale, [planf.as_str()]);
}
