use super::*;

fn line(from: &str, text: &str) -> Line {
    Line {
        from: from.into(),
        raw: format!("- {text}"),
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn an_answer_reads_its_fields_and_only_a_human_by() {
    let a = Answer::parse(r#"{"n": 2.5, "action": "dup", "line": 1, "plan": true, "by": "human", "rows": ["a", 3, "b\tc"], "why": "x\ny"}"#).unwrap();
    assert_eq!(
        (a.n, a.of, a.plan, a.by.as_str(), a.why.as_str()),
        (2, Some(1), true, "human", "x y")
    );
    assert_eq!(a.rows, vec!["a", "b c"]);
    let b = Answer::parse(r#"{"n": 1, "line": "1", "by": "me", "plan": "yes"}"#).unwrap();
    assert_eq!((b.of, b.plan, b.by.as_str()), (None, false, "model"));
}

#[test]
fn a_lines_leading_tags_do_not_hide_its_row_type() {
    let row = |t: &str| typed_row(t, "fix feat");
    let tagged = "#agent #p:p #rbw/Key #from/sc-3 #high fix(x): y #size/s";
    let moved = "fix(x): y #size/s #rbw/Key #high";
    assert_eq!(row(tagged).as_deref(), Some(moved));
    // A tag the board refuses would fail the whole filing.
    let refused = "#medium #low fix(x): y #high";
    assert_eq!(row(refused).as_deref(), Some("fix(x): y #high"));
    let full = format!("fix(x): {}", "y".repeat(ROW_CHARS - 8));
    let named = format!("#agent #from/a-long-plan-name-p1 {full}");
    assert_eq!(row(&named), Some(full), "the line's own tags take no room");
    assert_eq!(row("fix(x): y").as_deref(), Some("fix(x): y"));
    assert_eq!(row("#agent #size/xl feat(x): y"), None, "to be split first");
    let caused = "#high fix(x): y <!-- cause:runner:gc -->";
    let kept = "fix(x): y #high <!-- cause:runner:gc -->";
    assert_eq!(row(caused).as_deref(), Some(kept));
    assert_eq!(row("#agent look at x"), None, "no type: the planner's");
    assert_eq!(row(&format!("fix(x): {}", "y".repeat(ROW_CHARS))), None);
}

/// Folded in, the follow-up would close with the row its own session works.
#[test]
fn a_dup_of_the_row_its_own_session_works_files_as_its_own_row() {
    let record = std::env::temp_dir().join(format!("triage-own-row-{}.jsonl", std::process::id()));
    let mut added = crate::ingest::Event::new("item-added", "p", "running", "x (P2)");
    (added.id, added.item) = (Some("sc-7".into()), Some("my-plan-p2".into()));
    std::fs::write(
        &record,
        format!("{}\n", serde_json::to_string(&added).unwrap()),
    )
    .unwrap();
    let mut p = Pass {
        record: record.clone(),
        ..Default::default()
    };
    let board = json!({"rows": [
        {"id": "sc-3", "state": "open", "project": "p", "owner": "agent"},
        {"id": "sc-7", "state": "open", "project": "p", "owner": "agent"},
    ]});
    let mut own = |id: &str, from: &str| {
        let a = Answer::parse(
            &json!({"n": 1, "action": "dup", "id": id, "rows": ["fix(x): y"]}).to_string(),
        );
        let text = format!("#agent #from/{from} fix(x): y");
        p.own_link_dup(1, &a.unwrap(), &text, &board, "").is_some()
    };
    assert!(own("sc-3", "sc-3"), "the session is named by its row");
    assert!(
        own("sc-7", "my-plan-p2"),
        "by its item, which the record ties to the row"
    );
    assert!(
        !own("sc-3", "sc-5"),
        "another row's session: the dup stands"
    );
    assert!(
        !own("sc-3", "my-plan-p2"),
        "another row's item: the dup stands"
    );
    std::fs::remove_file(record).unwrap();
}

#[test]
fn the_item_of_a_line_is_its_from_word_unless_it_waits_on_it() {
    assert_eq!(from_item("fix(a): b #from/Ar-12.x"), "ar-12");
    assert_eq!(from_item("x #from/agent-ask-deliver.service"), "");
    assert_eq!(follow_up_of("x #from/ar-1"), "ar-1");
    assert_eq!(follow_up_of("x #from/ar-1 #outbox/ar-1"), "");
    assert!(blocker_line("x #WHY/blocks-work"));
    assert!(has_plan_word("a #plan b") && !has_plan_word("a #plan/slug"));
}

#[test]
fn a_blocker_files_at_high_with_its_reason_unless_its_own_is_high() {
    let board = json!({"rows": [{"id": "ar-9", "project": "p", "state": "open", "tags": ["outbox/s1"]}], "inbox": {"lines": []}});
    let text = "fix(a): b #from/s1";
    assert_eq!(blocker_of(text, &board), Some(("p".into(), "ar-9".into())));
    assert_eq!(
        blocker_row("fix(a): b #why/tidy #normal", text, &board, None),
        "fix(a): b #high #why/blocks-work"
    );
    assert_eq!(
        blocker_row("fix(a): b #URGENT", text, &board, None),
        "fix(a): b #urgent #why/blocks-work"
    );
    let list = vec![Reason {
        slug: "red-main".into(),
        priority: "high".into(),
        only: false,
    }];
    assert_eq!(
        blocker_row("fix(a): b #why/red-main", text, &board, Some(&list)),
        "fix(a): b #why/red-main"
    );
    // a marked blocker of the same item waiting in the inbox takes the place of an unmarked one
    let waits = json!({"rows": board["rows"], "inbox": {"lines": [{"raw": "- fix(a): c #from/s1 #why/blocks-work"}]}});
    assert_eq!(blocker_of(text, &waits), None);
    assert!(blocker_of("fix(a): c #from/s1 #why/blocks-work", &waits).is_some());
}

#[test]
fn the_context_names_the_outbox_lines_written_beside_it() {
    let lines = [line("outbox", "a"), line("outbox", "b"), line("p", "c")];
    assert_eq!(
        ask_context(&lines, 2, "b"),
        "Your outbox line: b. Written before it: a"
    );
    assert_eq!(
        ask_context(&lines, 1, "a"),
        "Your outbox line: a. Written after it: b"
    );
}

#[test]
fn routed_args_need_both_halves_of_the_brief() {
    assert_eq!(routed_args("agent", "g", ""), vec!["--owner", "agent"]);
    assert_eq!(
        routed_args("", "g", "c"),
        vec!["--detail", "goal: g", "--detail", "check: c"]
    );
}

/// A dry pass (it writes nothing, and counts what it would do) on projects p, q, r and s.
fn dry(rows: Value) -> Pass {
    let projects: Vec<Value> = ["p", "q", "r", "s"]
        .iter()
        .map(|p| json!({"project": p, "profile": "x"}))
        .collect();
    Pass {
        dry: true,
        board_v: json!({"projects": projects, "rows": rows}),
        ..Default::default()
    }
}

/// The pass's route at line `n`.
fn at<'a>(p: &Pass, lines: &'a [Line], n: usize) -> Route<'a> {
    let mut r = Route::new(lines, p.board_v.clone());
    r.n = n;
    r
}

fn says(v: Value) -> Answer {
    Answer::parse(&v.to_string()).unwrap()
}

/// An open agent row of p, its `was:` line from session s1.
fn open_row() -> Value {
    json!([{"id": "p-1", "project": "p", "owner": "agent", "state": "open", "type": "fix",
                "text": "fix(a): one", "details": ["goal: x", "was: fix(a): one #from/s1"]}])
}

#[test]
fn a_repeat_joins_the_row_its_line_filed_whichever_answer_came_first() {
    let lines = [line("p", "fix(a): b"), line("p", "fix(a): b again")];
    let mut p = dry(json!([]));
    let given = vec![
        r#"{"n": 2, "action": "dup", "line": 1}"#.to_string(),
        r#"{"n": 1, "action": "file", "rows": ["fix(a): b"]}"#.to_string(),
    ];
    assert_eq!(p.route(&lines, Some(given)), 0);
    assert_eq!((p.filed, p.kept), (2, 0));
}

#[test]
fn only_the_first_answer_to_a_real_line_counts_and_the_rest_wait() {
    let mut lines = [line("p", "a"), line("p", "b"), line("p", "c")];
    lines[1].raw.clear();
    let mut p = dry(json!([]));
    let file = |n: usize| json!({"n": n, "action": "file", "rows": ["fix(a): b"]}).to_string();
    let given = [0, 1, 1, 2, 4].map(file).to_vec();
    assert_eq!(p.route(&lines, Some(given)), 0);
    assert_eq!((p.filed, p.kept), (1, 2), "lines 2 and 3 are asked again");
}

#[test]
fn a_left_line_names_the_projects_its_nearest_neighbours_went_to() {
    let mut lines: Vec<Line> = ["a", "b", "c", "d", "e"]
        .map(|t| line("outbox", t))
        .to_vec();
    lines[3].from = "s".into();
    let p = dry(json!([]));
    let near = |lines: &[Line], dests: &[(usize, &str)]| {
        let mut r = at(&p, lines, 3);
        r.line_dest = dests.iter().map(|(n, d)| (*n, d.to_string())).collect();
        r.near(3)
    };
    assert_eq!(
        near(&lines, &[(1, "r"), (2, "p"), (4, "s"), (5, "q")]),
        "p,q"
    );
    assert_eq!(near(&lines, &[(1, "r"), (2, ""), (5, "r")]), "r");
    assert_eq!(near(&lines, &[(5, "q")]), "q");
    assert_eq!(near(&lines, &[(3, "p"), (4, "s")]), "");
    lines[2].near = vec!["x".into(), "y".into()];
    assert_eq!(near(&lines, &[(2, "p")]), "x,y", "the first sweep's stand");
}

#[test]
fn a_lines_own_words_pick_its_project_only_for_an_outbox_line_filed_on_the_board() {
    let mut p = dry(json!([]));
    let mut of = |from: &str, own: &str, action: &str, why: &str| {
        let a = says(json!({"n": 1, "action": action, "project": "p", "own": own}));
        p.verdict_dest(from, 1, &a, why)
    };
    let own = ("q".to_string(), "own words: q; model: w".to_string());
    assert_eq!(of("outbox", "q", "file", "w"), own);
    assert_eq!(
        of("outbox", "q", "file", "").1,
        "own words: q; model: no why"
    );
    let model = ("p".to_string(), "model: w".to_string());
    assert_eq!(
        of("p", "q", "file", "w"),
        model,
        "an inbox line has a project"
    );
    assert_eq!(
        of("outbox", "q", "dup", "w"),
        model,
        "a dup goes to its row"
    );
    assert_eq!(of("outbox", "nope", "file", "w"), model, "no such project");
    assert_eq!(of("outbox", "", "file", "w"), model);
    assert_eq!(
        of("outbox", "p", "file", ""),
        ("p".into(), "model: no why".into())
    );
}

#[test]
fn an_ask_offers_three_board_projects_once_each_in_the_models_order() {
    let p = dry(json!([]));
    let a = says(json!({"n": 1, "projects": ["s,nope", "q", " ", "s", "p", "r"]}));
    assert_eq!(p.ask_projects(&a), ["s", "q", "p"]);
}

#[test]
fn only_a_persons_outbox_line_is_asked_about() {
    let asks = |l: Line| {
        let (mut p, lines) = (dry(json!([])), [l]);
        let given = json!({"n": 1, "action": "ask", "projects": ["p"]}).to_string();
        p.route(&lines, Some(vec![given]));
        (p.asked, p.kept)
    };
    assert_eq!(asks(line("outbox", "look")), (1, 0));
    assert_eq!(asks(line("p", "look")), (0, 1));
    assert_eq!(asks(line("outbox", "look #from/s1")), (0, 1));
}

#[test]
fn a_dup_takes_its_project_and_lane_from_the_open_row_not_the_model() {
    let lines = [line("outbox", "a")];
    let mut p = dry(open_row());
    let mut dup = |id: &str| {
        let mut r = at(&p, &lines, 1);
        let mut a =
            says(json!({"n": 1, "action": "dup", "id": id, "project": "q", "lane": "human"}));
        let args = p.dup_args(&mut r, &mut a);
        (args, a.dest, r.left_why.remove(&1))
    };
    let (args, dest, _) = dup("p-1");
    assert_eq!(args.unwrap(), ["--dup", "p-1", "--owner", "agent"]);
    assert_eq!(dest, "p");
    let (args, dest, _) = dup("p-9");
    assert_eq!(args.unwrap(), ["--dup", "p-9", "--owner", "human"]);
    assert_eq!(dest, "", "no such row, so no project to file on");
    let (args, _, left) = dup("");
    assert_eq!((args, left.as_deref()), (None, Some("dup of no row")));
}

#[test]
fn a_repeat_of_a_line_that_filed_no_row_is_left_with_that_lines_reason() {
    let lines = [line("outbox", "a"), line("outbox", "b")];
    let mut p = dry(json!([]));
    let mut r = at(&p, &lines, 2);
    let mut a = says(json!({"n": 2, "action": "dup", "line": 1}));
    assert_eq!(p.dup_args(&mut r, &mut a), None);
    assert_eq!(r.left_why[&2], "dup of line 1, which filed no row");
    r.line_left.insert(1, "paused: p: shut".into());
    assert_eq!(p.dup_args(&mut r, &mut a), None);
    assert_eq!(r.left_why[&2], "paused: p: shut");
    r.line_id.insert(1, "p-7".into());
    r.line_dest.insert(1, "p".into());
    assert_eq!(p.dup_args(&mut r, &mut a).unwrap(), ["--dup", "p-7"]);
    assert_eq!(a.dest, "p");
}

#[test]
fn a_filed_line_is_a_want_unless_a_session_wrote_it() {
    let lines = [
        line("outbox", "b"),
        line("p", "b"),
        line("outbox", "b #from/s1"),
    ];
    let mut p = dry(json!([]));
    let a = says(
        json!({"n": 1, "action": "file", "project": "p", "lane": "agent", "rows": ["fix(a): b #of/p-99", ""]}),
    );
    let mut args = |n: usize| {
        let (args, rows) = p.file_args(&mut at(&p, &lines, n), &a, "w").unwrap();
        assert_eq!(rows, ["fix(a): b"], "no such epic, and no empty row");
        args
    };
    assert_eq!(args(1), ["--owner", "agent", "--want", "outbox"]);
    assert_eq!(args(2), ["--owner", "agent", "--want", "human"]);
    assert_eq!(args(3), ["--owner", "agent"]);
}

#[test]
fn work_that_needs_a_plan_waits_in_its_projects_inbox() {
    let filed = |text: &str, v: Value| {
        let lines = [line("outbox", text)];
        let mut p = dry(json!([]));
        let mut r = at(&p, &lines, 1);
        let got = p.file_args(&mut r, &says(v), "w").is_some();
        (got, r.line_dest.remove(&1), r.left_why.remove(&1))
    };
    let row = "fix(a): b";
    let planned = (false, Some("p".to_string()), None);
    let on_p = |plan: bool, row: &str| json!({"n": 1, "action": "file", "project": "p", "plan": plan, "rows": [row]});
    assert_eq!(filed("b", on_p(false, row)), (true, None, None));
    assert_eq!(filed("b", on_p(true, row)), planned);
    assert_eq!(filed("b #plan", on_p(false, row)), planned);
    assert_eq!(filed("b", on_p(false, "fix(a): b #plan")), planned);
    let nowhere = json!({"n": 1, "action": "file", "plan": true});
    assert_eq!(
        filed("b", nowhere),
        (false, None, Some("no project".into()))
    );
    let no_row = json!({"n": 1, "action": "file", "project": "p", "rows": [""]});
    assert_eq!(filed("b", no_row), (false, None, Some("no row".into())));
}

#[test]
fn a_dup_of_the_row_a_line_hangs_on_files_as_its_own_row() {
    let board = json!({"rows": open_row()});
    let own = |text: &str, lane: &str, dest: &str, extra: Value| {
        let mut v =
            json!({"n": 1, "action": "dup", "id": "p-1", "lane": lane, "rows": ["fix(a): c"]});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        let got = dry(json!([])).own_link_dup(1, &says(v), text, &board, dest);
        got.map(|(d, l, rows)| {
            assert_eq!(rows, ["fix(a): c"]);
            format!("{d} {l}")
        })
    };
    let none = || json!({});
    let of = |text: &str, lane: &str, dest: &str| own(text, lane, dest, none());
    assert_eq!(
        of("c #of/p-1", "", "").as_deref(),
        Some("p agent"),
        "the parent's lane"
    );
    assert_eq!(
        of("c #of/p-1", "human", "q").as_deref(),
        Some("q human"),
        "the verdict's"
    );
    assert_eq!(
        of("c #after/p-1", "", "").as_deref(),
        Some("p human"),
        "a person's wait"
    );
    assert_eq!(
        of("c #after/p-1 #agent", "", "").as_deref(),
        Some("p agent")
    );
    assert_eq!(
        of("c #after/p-1 #from/s9", "", "").as_deref(),
        Some("p agent")
    );
    assert_eq!(of("c", "", ""), None, "no link: the dup stands");
    let text = "c #of/p-1";
    assert_eq!(own(text, "", "", json!({"action": "file"})), None);
    assert_eq!(own(text, "", "", json!({"line": 1})), None);
    assert_eq!(
        own("c #of/p-9", "", "", json!({"id": "p-9"})),
        None,
        "no open row"
    );
}

#[test]
fn two_lines_of_one_session_in_other_words_are_two_rows() {
    let lines = [
        line("p", "fix(a): one #from/s1"),
        line("p", "fix(b): two #from/s1"),
        line("p", "fix(a): One #from/s1 #high"),
        line("p", "fix(b): two #from/s2"),
        line("p", "fix(b): two"),
    ];
    let p = dry(open_row());
    let sibling = |n: usize, v: Value| {
        let mut r = at(&p, &lines, n);
        r.line_dest.insert(1, "q".into());
        p.sibling_dup(&r, &says(v), &lines[n - 1].text)
    };
    let of = || json!({"n": 1, "action": "dup", "line": 1});
    let id = || json!({"n": 1, "action": "dup", "id": "p-1"});
    for (say, dest) in [(of(), "q"), (id(), "p")] {
        assert_eq!(sibling(2, say.clone()).as_deref(), Some(dest));
        assert_eq!(sibling(3, say.clone()), None, "the same words sent again");
        assert_eq!(sibling(4, say.clone()), None, "another session's");
        assert_eq!(sibling(5, say), None, "no session's");
    }
    assert_eq!(
        sibling(2, json!({"n": 1, "action": "file", "id": "p-1"})),
        None
    );
    assert_eq!(
        sibling(2, json!({"n": 1, "action": "dup", "id": "p-9"})),
        None
    );
}

#[test]
fn a_blocker_the_model_would_pass_over_is_filed_for_an_agent() {
    let p = json!([{"id": "p-9", "project": "p", "state": "open", "tags": ["outbox/s1"]}]);
    let mut p = dry(p);
    let lines = [line("outbox", "fix(a): b #from/s1")];
    let mut of = |action: &str, dest: &str| {
        let r = at(&p, &lines, 1);
        p.file_instead(&r, &says(json!({"n": 1, "action": action})), dest, "w")
    };
    let filed = |dest: &str| {
        let how = "blocks row p-9, filed as its #after gate; w".to_string();
        let rows = vec!["fix(a): b #from/s1".to_string()];
        Some((dest.to_string(), "agent".to_string(), rows, how))
    };
    assert_eq!(of("skip", ""), filed("p"));
    assert_eq!(of("improvement", "q"), filed("q"));
    assert_eq!(of("file", "p"), None);
}

#[test]
fn a_filed_line_records_its_row_and_project_and_one_with_no_project_is_left() {
    let lines = [line("outbox", "b"), line("p", "c")];
    let land = |n: usize, action: &str, dest: &str| {
        let mut p = dry(json!([]));
        let mut r = at(&p, &lines, n);
        let a = says(json!({"n": n, "action": action, "project": dest}));
        p.land_verdict(&mut r, &a, Vec::new(), vec!["fix(a): b".into()], "w");
        let id = r.line_id.contains_key(&n);
        (
            p.routed,
            p.filed,
            id,
            r.line_dest.remove(&n),
            r.left_why.len(),
        )
    };
    let to = |d: &str| Some(d.to_string());
    assert_eq!(land(1, "file", "q"), (1, 1, true, to("q"), 0));
    assert_eq!(land(1, "file", ""), (0, 0, false, None, 1));
    assert_eq!(land(2, "file", "q"), (0, 1, true, to("q"), 0));
    assert_eq!(land(2, "dup", ""), (0, 1, false, to("p"), 0));
}

#[test]
fn a_refused_row_waits_in_its_inbox_named_by_why_the_board_refused_it() {
    let refused = |words: &str| {
        let mut p = dry(json!([]));
        p.gate_why = words.into();
        assert_eq!(p.gate_refused("p", "- b", "b", "p"), 2);
        assert_eq!(p.kept, 1);
        p.left_why
    };
    let shut = "Error: x\np is paused for intake";
    assert_eq!(refused(shut), "paused: p: p is paused for intake");
    assert_eq!(refused("no room"), "the board refused it: no room");
    assert_eq!(refused(""), "the board refused it: exit 6");
}

#[test]
fn a_passed_over_line_is_left_unless_a_session_wrote_it_or_it_is_vague() {
    let skip = |from: &str, text: &str, v: Value| {
        let (mut p, lines) = (dry(json!([])), [line(from, text)]);
        p.route(&lines, Some(vec![v.to_string()]));
        (p.kept, p.dropped, p.vague)
    };
    let say = |class: &str| json!({"n": 1, "action": "skip", "class": class, "why": "w"});
    assert_eq!(skip("outbox", "b", say("")), (1, 0, vec![]));
    assert_eq!(skip("p", "b", say("")), (1, 0, vec![]));
    assert_eq!(skip("p", "b #from/s1", say("vague")), (0, 1, vec![]));
    let held: Vec<(String, String, String)> = vec![("p".into(), "b".into(), "w".into())];
    assert_eq!(skip("p", "b", say("vague")), (0, 0, held));
    let unknown = json!({"n": 1, "action": "dance"});
    assert_eq!(skip("outbox", "b", unknown), (1, 0, vec![]));
}

#[test]
fn a_kept_idea_names_the_project_it_went_to() {
    let lines = [line("outbox", "b")];
    let mut p = dry(json!([]));
    let mut idea = |dest: &str| {
        let mut r = at(&p, &lines, 1);
        p.route_one(
            &mut r,
            says(json!({"n": 1, "action": "idea", "project": dest})),
        );
        r.line_dest.remove(&1)
    };
    assert_eq!(idea("q").as_deref(), Some("q"));
    assert_eq!(idea("nope"), None);
}

/// An epic proposal's verdict: its project, and the pass's filed, dropped and failed counts.
fn proposal(from: &str, v: Value, left: &str) -> (Option<String>, [u32; 3]) {
    let lines = [line(from, "epic(menu): one outcome #from/s1")];
    let mut p = dry(
        json!([{"id": "q-1", "project": "q", "type": "epic", "state": "open", "text": "epic(menu): x"}]),
    );
    let mut r = at(&p, &lines, 1);
    let a = says(v);
    let (dest, why) = (a.dest.clone(), a.why.clone());
    let got = p.apply_proposal(&mut r, &a, &dest, &why, "w");
    assert_eq!(r.left_why.get(&1).map_or("", String::as_str), left);
    (got, [p.filed, p.dropped, p.failed])
}

#[test]
fn a_proposed_epic_joins_only_an_open_epic() {
    let dup = |id: &str| json!({"n": 1, "action": "dup", "id": id, "project": "p"});
    let joined = (Some("q".to_string()), [1, 0, 0]);
    assert_eq!(proposal("outbox", dup("q-1"), ""), joined);
    assert_eq!(proposal("p", dup("q-1"), ""), joined);
    let none = (None, [0, 0, 0]);
    let why = "dup of q-9, which is no open epic";
    assert_eq!(proposal("outbox", dup("q-9"), why), none);
    let why = "dup of no row, which is no open epic";
    assert_eq!(proposal("outbox", dup(""), why), none);
}

#[test]
fn a_proposed_epic_is_filed_on_its_project_in_the_models_words_or_its_own() {
    let file = |dest: &str, rows: &[&str]| json!({"n": 1, "action": "file", "project": dest, "rows": rows});
    let on = |p: &str| (Some(p.to_string()), [1, 0, 0]);
    assert_eq!(proposal("outbox", file("q", &[]), ""), on("q"));
    assert_eq!(proposal("p", file("", &[]), ""), on("p"));
    assert_eq!(proposal("p", file("q", &["fix(a): b"]), ""), on("q"));
    let none = (None, [0, 0, 0]);
    assert_eq!(proposal("outbox", file("", &[]), "no project"), none);
    let bad = file("q", &["#new epic(Bad System): x"]);
    assert_eq!(
        proposal("p", bad, ""),
        (None, [0, 0, 1]),
        "its own words, refused"
    );
}

#[test]
fn a_proposed_epic_is_passed_over_only_with_a_why() {
    let skip = |why: &str| json!({"n": 1, "action": "skip", "project": "q", "why": why});
    assert_eq!(
        proposal("outbox", skip("w"), ""),
        (Some("q".into()), [0, 1, 0])
    );
    let no_why = "skip of an epic proposal with no why";
    assert_eq!(proposal("outbox", skip(""), no_why), (None, [0, 0, 0]));
    let ask = json!({"n": 1, "action": "ask"});
    assert_eq!(proposal("outbox", ask, "skipped"), (None, [0, 0, 0]));
}

#[test]
fn the_prompt_shows_each_projects_eight_newest_open_rows() {
    let row = |n: usize| json!({"id": format!("p-{n}"), "project": "p", "owner": "agent", "state": "open", "since": format!("2026-12-0{n}"), "text": "x".repeat(200)});
    let mut rows: Vec<Value> = (1..=9).map(row).collect();
    rows.push(json!({"id": "a-1", "project": "a", "owner": null, "state": "open", "text": "t"}));
    rows.push(json!({"id": "a-2", "project": "a", "state": "done"}));
    rows.push(json!({"id": "", "project": "a", "state": "open"}));
    rows.push(json!({"id": "z-1", "state": "open"}));
    let shown = newest_rows(&json!({"rows": rows}));
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[0], "a-1\ta\tnull\tt");
    let ids: Vec<&str> = lines[1..].iter().map(|l| &l[..3]).collect();
    assert_eq!(
        ids,
        ["p-9", "p-8", "p-7", "p-6", "p-5", "p-4", "p-3", "p-2"]
    );
    assert_eq!(lines[1].len(), 160);
}

#[test]
fn the_prompt_numbers_each_line_with_what_was_learned_of_it() {
    let mut lines = [line("outbox", "a"), line("p", "b")];
    lines[0].hint = "zz".into();
    lines[0].near = vec!["p".into(), "q".into()];
    lines[1].details = vec!["more".into()];
    assert_eq!(
            route_batch(&lines),
            "1. [outbox] a (tagged #p:zz, which is no project; it may name one of the projects above) (asked before: the lines written beside it went to p and q)\n2. [p] b\n   more\n"
        );
    let b = json!({"projects": [{"project": "q", "profile": "y"}, {"project": "p", "profile": "x"}, {"project": "q", "profile": "y"}]});
    assert_eq!(project_names(&b), "p (x), q (y)");
}

#[test]
fn a_models_answer_cannot_claim_a_person_chose_it() {
    let block = [r#"{"n":1,"by":"human"}"#, "chatter", "[1]"];
    assert_eq!(unclaimed(&block), [r#"{"n":1}"#]);
}

#[test]
fn a_size_or_plan_tag_sends_a_line_to_a_shaping_session() {
    for (text, want) in [
        ("a kit #size/l", true),
        ("#size/xl a kit", true),
        ("a kit #Plan", true),
        ("a kit #size/m", false),
        ("plan a kit", false),
    ] {
        assert_eq!(shaped(text), want, "{text}");
    }
}

#[test]
fn only_the_gates_own_words_read_as_no_evidence() {
    let mut p = Pass::default();
    assert!(!p.no_evidence());
    p.gate_why = "p is paused for intake".into();
    assert!(!p.no_evidence());
    p.gate_why = format!("refused: {}", crate::gate::GATE_MARK);
    assert!(p.no_evidence());
}

#[test]
fn a_want_names_the_outbox_or_the_person() {
    assert_eq!(
        (want_channel("outbox"), want_channel("p")),
        ("outbox", "human")
    );
}
