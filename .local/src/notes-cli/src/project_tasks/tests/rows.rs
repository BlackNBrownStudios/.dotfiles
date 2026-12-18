use super::*;

#[test]
fn an_exact_pick_hits_only_its_own_line_byte_for_byte() {
    let raw = "- [ ] Second task #high";
    let pick = Pick::new(raw, true).unwrap();
    assert!(pick.hits("- [ ] Second task #high"));
    assert!(
        pick.hits("- [ ] Second task #high  "),
        "trailing space is not an edit"
    );
    // Every edit someone else could have made since the UI read the row.
    assert!(!pick.hits("- [ ] second task #high"), "retexted");
    assert!(!pick.hits("- [/] Second task #high"), "started");
    assert!(!pick.hits("- [x] Second task #high"), "ticked");
    assert!(!pick.hits("- [ ] Second task #low"), "reprioritised");
    assert!(
        !pick.hits("- [ ] Second task #high and more"),
        "a longer row"
    );
    // A marker is part of the line: another row's marker is an edit.
    let marked = Pick::new("- [ ] Second task #high <!-- id:x-1 -->", true).unwrap();
    assert!(marked.hits("- [ ] Second task #high <!-- id:x-1 -->"));
    assert!(
        !marked.hits("- [ ] Second task #high <!-- id:x-2 -->"),
        "another marker"
    );
    // Words still match by contained, case-folded text.
    assert!(w("SECOND").hits("- [ ] Second task #high"));
}

#[test]
fn a_pick_refuses_what_could_match_the_wrong_row() {
    assert!(
        Pick::new("  ", false).is_err(),
        "empty words match every row"
    );
    assert!(
        Pick::new("second task", true).is_err(),
        "exact needs the whole line"
    );
    assert!(
        Pick::new("- [x] done task", true).is_err(),
        "a closed row is never a target"
    );
    assert!(
        Pick::new("- [ ] ", true).is_err(),
        "the placeholder is not a row"
    );
}

#[test]
fn an_exact_pick_refuses_twin_rows() {
    let dir = std::env::temp_dir().join(format!("ptask-twins-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let sheet = dir.join("README.md");
    let row = "- [ ] Same row #high";
    fs::write(&sheet, format!("## Tasks\n{row}\n- [ ] other\n")).unwrap();
    let pick = Pick::new(row, true).unwrap();
    assert!(pick.sole_in(&sheet).is_ok(), "one copy is fine");
    // NEGATIVE CONTROL: a second identical line anywhere on the sheet is refused.
    fs::write(
        &sheet,
        format!("## Tasks\n{row}\n\n---\n### Done\n\n## Backlog\n{row}\n"),
    )
    .unwrap();
    assert!(pick.sole_in(&sheet).is_err());
    // Words picks keep their first-match behaviour.
    assert!(w("same").sole_in(&sheet).is_ok());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_stale_exact_pick_moves_nothing() {
    let stale = Pick::new("- [ ] spawn bug that was renamed since", true).unwrap();
    assert!(retarget(SRC, &stale, (0, 5, 0), SRC_CUR).is_none());
    assert!(lift(&stale, None).unwrap().is_none());
}

#[test]
fn a_prose_readme_grows_the_sections_at_its_end() {
    let dir = std::env::temp_dir().join(format!("ptask-prose-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.2.0\n\nsome prose\n",
    )
    .unwrap();

    let body = fs::read_to_string(ensure_task_sheet(&dir, "demo").unwrap()).unwrap();
    assert!(
        body.starts_with("# demo\nVersion: v0.2.0\n\nsome prose\n"),
        "{body}"
    );
    assert!(body.ends_with(&sheet::skeleton()), "{body}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_fresh_sheet_carries_the_sections_and_no_version() {
    let dir = std::env::temp_dir().join(format!("ptask-fresh-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let body = fs::read_to_string(ensure_task_sheet(&dir, "demo").unwrap()).unwrap();
    assert_eq!(body, format!("# demo\n\n{}", sheet::skeleton()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn list_positions_cover_only_open_tasks() {
    let open: Vec<_> = sheet::open_rows(SHEET)
        .into_iter()
        .map(|(_, l)| md::task_key(l))
        .collect();
    // the two todos + the in-progress task; NOT the checked one, NOT the backlog item
    assert_eq!(open, vec!["first task", "doing this", "second task"]);
}

#[test]
fn edit_first_ticks_only_the_matching_task() {
    let (out, matched) = md::edit_first_in_section(
        SHEET,
        sheet::TASKS,
        |l| is_match(l, "second"),
        |l| Some(md::set_checkbox(l, 'x')),
    )
    .unwrap();
    assert!(matched.contains("second task"));
    assert!(out.contains("- [x] second task"));
    // the backlog task in the next section is untouched
    assert!(out.contains("## Backlog\n- [ ] later"));
}

#[test]
fn an_epic_never_closes_on_a_pr_alone() {
    // NEGATIVE CONTROL: before this, `ptask done <epic> --proof pr:1` closed it as done.
    let epic = "- [ ] epic(ui): one page <!-- id:ar-1 -->";
    for landed in ["pr:1", "pr:1 pr:2", "https://github.com/a/b/pull/7"] {
        assert!(check_epic_proof(epic, landed).is_err(), "{landed}");
    }
    for seen in [
        "https://agents.example/p",
        "pr:1 run:42",
        "seen live by the human",
    ] {
        assert!(check_epic_proof(epic, seen).is_ok(), "{seen}");
    }
    // Every other row keeps closing on its PR.
    assert!(check_epic_proof("- [ ] fix(ui): a bug", "pr:1").is_ok());
}

// THE invariant the whole roadmap rests on. `notes board`, `notes ptask list` and the
// cockpit read the open version through this one function. If a row aimed later ever shows
// up here, the board starts advertising work that has not started.
#[test]
fn the_board_sees_the_open_version_and_none_of_the_roadmap() {
    let dir = std::env::temp_dir().join(format!("ptask-roadmap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("README.md"), ROADMAP).unwrap();

    let w = current_rows_for_dir(&dir).unwrap();
    let (ver, open): (_, Vec<_>) = (w.version, w.rows.into_iter().map(|r| r.text).collect());
    assert_eq!(ver, "v1.13.0");
    assert_eq!(
        open,
        vec!["- [ ] live one"],
        "planned work is not on the board"
    );
    let _ = fs::remove_dir_all(&dir);
}

// An agent board has no `Version:` line: its rows are read against the human sheet's.
#[test]
fn an_agent_board_reads_the_parents_version() {
    let dir = std::env::temp_dir().join(format!("ptask-board-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    fs::write(dir.join("README.md"), ROADMAP).unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "# demo\n\n## Tasks\n- [ ] now\n- [ ] after #v1.14.0\n",
    )
    .unwrap();

    let w = current_rows_for_dir(&dir.join("agent")).unwrap();
    let (ver, open): (_, Vec<_>) = (w.version, w.rows.into_iter().map(|r| r.text).collect());
    assert_eq!(ver, "v1.13.0");
    assert_eq!(open, vec!["- [ ] now"]);
    let _ = fs::remove_dir_all(&dir);
}

// The budget is a day of the weight the agent lane shipped with a PR in the last week: a
// close with no PR, an old close, and a human-lane close add nothing.
#[test]
fn the_board_budget_is_the_weight_shipped_with_a_pr_per_day() {
    let dir = std::env::temp_dir().join(format!("ptask-budget-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    let today = chrono::Local::now().date_naive();
    let old = today - chrono::Duration::days(30);
    fs::write(
        dir.join("README.md"),
        format!(
            "# demo\nVersion: v1.0.0\n\n## Tasks\n- [x] human #size/l <!-- pr:9 done:{today} -->\n"
        ),
    )
    .unwrap();
    fs::write(
        dir.join("agent/README.md"),
        format!(
            "# demo\n\n## Tasks\n- [ ] open #size/l\n### Done\n\
- [x] a #size/m <!-- pr:1 done:{today} -->\n\
- [x] b #size/l <!-- pr:2 done:{today} -->\n\
- [x] no pr #size/l <!-- done:{today} -->\n\
- [x] old #size/l <!-- pr:3 done:{old} -->\n"
        ),
    )
    .unwrap();
    let shipped = crate::projects::size_weight("- [x] a #size/m")
        + crate::projects::size_weight("- [x] b #size/l");
    assert_eq!(board_budget(&dir, 7), shipped);
    assert_eq!(board_budget(&dir, 1), shipped.div_ceil(7));
    assert_eq!(board_budget(&dir, 0), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_move_retags_the_row_where_it_stands() {
    let pick = w("live one");
    let (new, _, line) = retarget(ROADMAP, &pick, (1, 15, 0), ROADMAP_CUR).unwrap();
    assert_eq!(line, "- [ ] live one #v1.15.0");
    assert_eq!(
        new,
        ROADMAP.replace("- [ ] live one\n", "- [ ] live one #v1.15.0\n")
    );
}

// Moving a row to the release it is already aimed at matches nothing.
#[test]
fn a_move_onto_its_own_version_is_a_no_op() {
    assert!(retarget(ROADMAP, &w("planned one"), (1, 14, 0), ROADMAP_CUR).is_none());
    assert!(retarget(ROADMAP, &w("live one"), (1, 13, 0), ROADMAP_CUR).is_none());
}

// NEGATIVE CONTROL for the epic arm: with only the version test, an untagged epic read as
// the open version and `move --to <open>` matched nothing, so a planned epic could never
// be aimed at the release in flight. A plain untagged row is already there.
#[test]
fn an_untagged_epic_moved_to_the_open_version_takes_its_tag() {
    let sheet = "# demo\nVersion: v1.13.0\n\n## Tasks\n- [ ] feat(x): plain row\n\
                     - [ ] epic(x): the outcome <!-- id:dm-1 -->\n";
    let id = Pick::Id("dm-1".into());
    let (new, _, line) = retarget(sheet, &id, (1, 13, 0), ROADMAP_CUR).unwrap();
    assert_eq!(line, "- [ ] epic(x): the outcome #v1.13.0 <!-- id:dm-1 -->");
    assert!(new.contains(&line), "{new}");
    assert!(retarget(sheet, &w("plain row"), (1, 13, 0), ROADMAP_CUR).is_none());
    assert!(retarget(&new, &id, (1, 13, 0), ROADMAP_CUR).is_none());
    // A loose query never lands on the untagged epic: it would tag a row the words only
    // brushed past on the way to the one meant.
    assert!(retarget(sheet, &w("the outcome"), (1, 13, 0), ROADMAP_CUR).is_none());
}

// `move --to` must retag, or the next `sweep` strips the row back to the open version.
#[test]
fn a_moved_row_takes_its_new_tag_and_survives_a_sweep() {
    let sheet = "# demo\nVersion: v1.13.0\n\n## Tasks\n- [ ] stays\n- [ ] moved #v1.13.0 #urgent\n";
    let (new, _, line) = retarget(sheet, &w("moved"), (1, 14, 0), ROADMAP_CUR).unwrap();
    assert!(
        line.contains("#v1.14.0") && !line.contains("#v1.13.0"),
        "{line}"
    );
    assert!(
        !line.contains("#urgent"),
        "urgent is only legal in the open version: {line}"
    );
    let ctx = project_sweep::Ctx {
        today: chrono::Local::now().date_naive(),
        shape: crate::config::SheetShape::default(),
        open: ROADMAP_CUR,
        rewrite: true,
        systems: vec![],
        tiered: false,
        aim: None,
    };
    let swept = project_sweep::sweep_sheet(&new, &ctx).map_or(new.clone(), |(c, _)| c);
    assert!(
        swept
            .lines()
            .any(|l| l.contains("moved") && l.contains("#v1.14.0")),
        "{swept}"
    );
}

#[test]
fn a_target_must_be_a_version_and_not_behind_the_open_one() {
    assert!(parse_to("next").is_err());
    assert!(parse_to("v1.14").is_err());
    let e = refuse_behind((1, 12, 0), ROADMAP_CUR)
        .unwrap_err()
        .to_string();
    assert!(e.contains("behind the open version v1.13.0"), "{e}");
    assert!(refuse_behind((1, 13, 0), ROADMAP_CUR).is_ok());
    assert!(refuse_behind((0, 0, 1), None).is_ok());
}

// THE proof gate. A bare `done` must be refused - if this ever passes, "closed" and
// "finished" have come apart again and the roll gate above is counting nothing.
#[test]
fn an_open_twin_is_found_whatever_its_stamps_and_a_done_one_is_not() {
    let sheet = "## Tasks\n- [ ] fix(x): the thing #c1101 #high <!-- id:ar-1 -->\n- [x] feat(y): shipped #c1101\n";
    assert!(open_twin(sheet, "fix(x): the thing").is_some());
    assert!(open_twin(sheet, "fix(x): the thing, again").is_none());
    assert!(open_twin(sheet, "feat(y): shipped").is_none());
}

// A line waiting in `## Inbox` is not filed yet, so it twins nothing: triage files an epic
// proposal by adding its words while the line itself still waits there.
#[test]
fn a_line_waiting_in_the_inbox_is_no_twin() {
    let sheet = "## Inbox\n- [ ] #from/x epic(ui): a pause menu the player opens mid-match\n- [ ] land PR #12\n\n## Tasks\n- [ ] other\n";
    let epic = "epic(ui): a pause menu the player opens mid-match #new";
    assert!(open_twin(
        sheet,
        "#from/x epic(ui): a pause menu the player opens mid-match"
    )
    .is_none());
    assert!(near_twin(sheet, epic).is_none());
    assert!(pr_twin(sheet, "land PR #12").is_none());
    let filed = format!("{sheet}- [ ] {epic} <!-- id:sc-1 -->\n");
    assert!(
        near_twin(&filed, epic).is_some(),
        "the filed row still twins"
    );
}

#[test]
fn done_without_evidence_is_refused() {
    let e = proof_stamp(None, None).unwrap_err().to_string();
    assert!(e.contains("--proof"), "{e}");
    assert!(e.contains("--unverified"), "{e}");
    // blank is not evidence either
    assert!(proof_stamp(Some("  "), None).is_err());
    assert!(proof_stamp(None, Some("")).is_err());
    // and the two doors are alternatives, not a belt-and-braces
    assert!(proof_stamp(Some("pr:1"), Some("why")).is_err());
}

#[test]
fn points_set_the_size_band_and_replace_old_points() {
    let t = |v: &[&str]| v.iter().map(|t| tag_token(t).unwrap()).collect::<Vec<_>>();
    let row = "- [ ] row #size/s #ai <!-- id:ar-1 -->";
    assert_eq!(
        retag(row, &t(&["pts/5"]), &[]),
        "- [ ] row #ai #pts/5 #size/m <!-- id:ar-1 -->",
        "points rewrite the size to their band"
    );
    let scored = "- [ ] row #ai #pts/5 #size/m <!-- id:ar-1 -->";
    assert_eq!(
        retag(scored, &t(&["pts/2"]), &[]),
        "- [ ] row #ai #pts/2 #size/s <!-- id:ar-1 -->",
        "new points replace the old ones, and the band follows"
    );
    assert_eq!(
        retag(scored, &t(&["pts/3"]), &[]),
        "- [ ] row #ai #size/m #pts/3 <!-- id:ar-1 -->",
        "the same band keeps the size where it is"
    );
    assert!(tag_token("pts/4").is_err(), "4 is off the scale");
    assert!(tag_token("pts/x").is_err());
    assert!(
        tag_token("pts/21").is_err(),
        "xl is an epic's #size/, never points"
    );
    assert!(tag_token("pts/+5").is_err(), "digits only");
    assert_eq!(
        tag_token("pts/05").unwrap(),
        "#pts/5",
        "written back canonical"
    );
    assert_eq!(
        retag(scored, &t(&["pts/8", "size/s"]), &[]),
        "- [ ] row #ai #pts/8 #size/l <!-- id:ar-1 -->",
        "points win over a size added beside them"
    );
    assert_eq!(
        retag(scored, &t(&["size/l"]), &[]),
        "- [ ] row #ai #size/l <!-- id:ar-1 -->",
        "a bare resize drops the points it overrides"
    );
    assert_eq!(
        retag(
            "- [ ] row #pts/3 #ai #pts/8 #size/m <!-- id:ar-1 -->",
            &t(&["pts/1"]),
            &[]
        ),
        "- [ ] row #ai #pts/1 #size/s <!-- id:ar-1 -->",
        "every stray points tag goes"
    );
    assert_eq!(
        projects::size_name("- [ ] r #pts/5"),
        Some("m".into()),
        "no size tag: the band"
    );
    assert_eq!(
        projects::size_of("- [ ] r #pts/13 #size/l"),
        Some(13),
        "points are the weight"
    );
    assert_eq!(
        projects::size_of("- [ ] r #size/l"),
        Some(8),
        "no points: the size weighs"
    );
    assert_eq!(
        projects::points_of("- [ ] r #pts/4 #size/m"),
        None,
        "off-scale points are unscored"
    );
}

#[test]
fn a_tag_edit_adds_and_removes_whole_tags_and_keeps_one_size() {
    let row = "- [ ] row #size/s #ai <!-- id:ar-1 -->";
    let t = |v: &[&str]| v.iter().map(|t| tag_token(t).unwrap()).collect::<Vec<_>>();
    assert_eq!(
        retag(row, &t(&["requested"]), &t(&["#ai"])),
        "- [ ] row #size/s #requested <!-- id:ar-1 -->"
    );
    assert_eq!(
        retag(row, &t(&["size/l"]), &[]),
        "- [ ] row #ai #size/l <!-- id:ar-1 -->",
        "a new size replaces the old one"
    );
    assert_eq!(retag(row, &t(&["ai"]), &[]), row, "a tag it has is a no-op");
    let high = "- [ ] row #high #c1105 <!-- id:ar-1 -->";
    assert_eq!(
        retag(high, &t(&["low"]), &[]),
        "- [ ] row #c1105 #low <!-- id:ar-1 -->",
        "a new priority replaces the old one, even a less urgent one"
    );
    assert_eq!(
        retag(high, &t(&["c1107", "C1108", "ai"]), &[]),
        "- [ ] row #high #c1105 #ai <!-- id:ar-1 -->",
        "a stamped row keeps its one created stamp, whatever the case of the new one"
    );
    assert_eq!(
        retag("- [ ] row #high <!-- id:ar-1 -->", &t(&["c1107"]), &[]),
        "- [ ] row #high #c1107 <!-- id:ar-1 -->",
        "a row with no stamp takes one"
    );
    assert_eq!(
        retag("- [ ] row #c1104 #urgent #c1105", &[], &t(&["c1105"])),
        "- [ ] row #c1104 #urgent",
        "--remove clears a stray stamp"
    );
    assert_eq!(
        carry_tags(high, "fix(x): reworded #urgent"),
        "fix(x): reworded #urgent #c1105",
        "a rewrite's priority replaces the row's"
    );
    assert!(tag_token("v0.2.0")
        .unwrap_err()
        .to_string()
        .contains("move"));
    assert!(tag_token("two words").is_err());
    assert!(tag_token("#").is_err());
}

#[test]
fn a_text_edit_keeps_the_rows_gate_tags_as_cased_and_drops_its_other_words_tags() {
    let old = "check(watch): x tripped #size/s #plan #ask/dU3Ev0/a/b #after/ar-12 #hold/Unity";
    assert_eq!(
        carry_sizing(old, "check(watch): x tripped, why: y"),
        "check(watch): x tripped, why: y #size/s #ask/dU3Ev0/a/b #after/ar-12 #hold/Unity",
        "sizing and every gate ride over, #plan is words and goes"
    );
    assert_eq!(
        carry_sizing(old, "check(watch): x #size/m #ask/dU3Ev0/a/b"),
        "check(watch): x #size/m #ask/dU3Ev0/a/b #after/ar-12 #hold/Unity",
        "a typed sizing and a typed gate are not doubled"
    );
    assert_eq!(
        carry_sizing(old, "check(watch): x #hold/Android"),
        "check(watch): x #hold/Android #size/s #ask/dU3Ev0/a/b #after/ar-12",
        "a typed gate replaces the old gates of its kind, never joins them"
    );
    assert_eq!(
        carry_sizing(old, &carry_tags(old, "fix(x): y")),
        "fix(x): y #size/s #plan #ask/dU3Ev0/a/b #after/ar-12 #hold/Unity",
        "the --was path keeps each gate as cased"
    );
    // NEGATIVE CONTROL: a row with no gate gets none.
    assert_eq!(
        carry_sizing("fix(x): a #size/s", "fix(x): b"),
        "fix(x): b #size/s"
    );
}

#[test]
fn a_text_edit_keeps_the_rows_reason_unless_it_types_a_reason_or_a_priority() {
    // ar-6525: fleet-bench refreshes a red's row with `edit --text`, which kept the priority and
    // dropped its #why/, so the row counted as a prio_default again after every refresh.
    let old = "check(watch): x tripped #size/s #why/fault";
    assert_eq!(
        carry_sizing(old, "check(watch): x tripped again"),
        "check(watch): x tripped again #size/s #why/fault",
        "the reason rides over with the priority the edit keeps"
    );
    assert_eq!(
        carry_sizing(old, "check(watch): x #why/upkeep"),
        "check(watch): x #why/upkeep #size/s",
        "a typed reason replaces the old one, never joins it"
    );
    assert_eq!(
        carry_sizing(old, "check(watch): x #high"),
        "check(watch): x #high #size/s",
        "a typed priority takes no reason from the old row"
    );
    // A retext that types the row's own priority keeps its reason (ar-2363 lost #why/firing-alert
    // to a verify session's `--text ... #high`, 2026-11-30).
    let high = "check(watch): x tripped #size/s #why/firing-alert #high";
    assert_eq!(
        carry_sizing(high, "check(watch): x #high"),
        "check(watch): x #high #size/s #why/firing-alert",
        "the row's own priority typed again keeps the reason of it"
    );
    assert_eq!(
        carry_sizing(high, "check(watch): x #normal"),
        "check(watch): x #normal #size/s",
        "another priority still takes no reason from the old row"
    );
    // NEGATIVE CONTROL: a row with no reason gets none.
    assert_eq!(
        carry_sizing("check(watch): x #size/s", "check(watch): y"),
        "check(watch): y #size/s"
    );
}

#[test]
fn a_text_edit_keeps_the_rows_owner_unless_it_types_one() {
    // ar-10181: on a one-sheet board the #owner/ tag is the row's lane, and fleet-triage's
    // `--owner agent edit --text` of a red's row dropped it, so the row read as the human lane:
    // reds_unfixed lost its owner row and triage's next agent-lane edit failed.
    let old = "check(watch): x tripped #size/s #owner/agent <!-- id:ar-1 -->";
    assert_eq!(
        carry_sizing(old, "check(watch): x tripped again"),
        "check(watch): x tripped again #size/s #owner/agent",
        "the owner rides over: it is routing, not words"
    );
    assert_eq!(
        carry_sizing(old, "check(watch): x #owner/human"),
        "check(watch): x #owner/human #size/s",
        "a typed owner replaces the old one, never joins it"
    );
    assert_eq!(
        carry_sizing(old, &carry_tags(old, "fix(x): y")),
        "fix(x): y #size/s #owner/agent",
        "the --was rewrite carries the owner once, never twice"
    );
    // A value that names no lane is not carried: `--text` still clears a typo.
    assert_eq!(
        carry_sizing("fix(x): a #owner/agnt", "fix(x): b"),
        "fix(x): b"
    );
    // A tag inside the marker is record, not routing, and is not carried.
    assert_eq!(
        carry_sizing("fix(x): a <!-- was #owner/agent -->", "fix(x): b"),
        "fix(x): b"
    );
    // NEGATIVE CONTROL: a row with no owner gets none.
    assert_eq!(
        carry_sizing("check(watch): x #size/s", "check(watch): y"),
        "check(watch): y #size/s"
    );
}

#[test]
fn close_day_takes_a_past_day_and_refuses_a_future_or_malformed_one() {
    let today = chrono::Local::now().date_naive();
    assert_eq!(close_day(None).unwrap(), today);
    let past = chrono::NaiveDate::from_ymd_opt(2026, 10, 3).unwrap();
    assert_eq!(close_day(Some("2026-10-03")).unwrap(), past);
    let next = (today + chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    assert!(close_day(Some(&next))
        .unwrap_err()
        .to_string()
        .contains("future"));
    assert!(close_day(Some("last week")).is_err());
}

#[test]
fn done_stamps_the_day_it_closed_and_reads_it_back() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let row = md::add_marker("- [x] shipped <!-- id:ar-1 -->", &done_token(day));
    assert_eq!(row, "- [x] shipped <!-- id:ar-1 done:2026-11-05 -->");
    assert_eq!(done_on(&row), Some(day));
    assert_eq!(done_on("- [x] shipped <!-- done:soon -->"), None);
}

#[test]
fn both_doors_produce_a_stamp_and_the_unverified_one_says_so() {
    assert_eq!(proof_stamp(Some("pr:1142"), None).unwrap(), "pr:1142");
    assert_eq!(
        proof_stamp(None, Some("no staging seed")).unwrap(),
        "unverified: no staging seed"
    );
}

// The stamp joins whatever marker the line already carries rather than opening a
// second comment - `id:`/`ask:` readers scan inside the one comment.
#[test]
fn the_stamp_merges_into_an_existing_marker() {
    let line = "- [ ] facility save 400 #ai <!-- id:pmp-602 -->";
    let out = md::add_marker(&md::set_checkbox(line, 'x'), "pr:1142");
    assert_eq!(
        out,
        "- [x] facility save 400 #ai <!-- id:pmp-602 pr:1142 -->"
    );
    assert_eq!(out.matches("<!--").count(), 1);
}

#[test]
fn the_stamp_opens_a_marker_on_a_bare_line() {
    let out = md::add_marker("- [x] plain task", "unverified: no artifact");
    assert_eq!(out, "- [x] plain task <!-- unverified: no artifact -->");
}

#[test]
fn a_move_drops_an_of_naming_no_row_in_the_destination_and_keeps_one_it_holds() {
    let src = SRC.replace("menu polish #low", "menu polish #low #of/ar-9");
    let lifted = |held: &[&str]| {
        let held = held.iter().map(|s| s.to_string()).collect();
        let m = lift_into(&src, DEST, &w("menu polish"), None, None, &held)
            .unwrap()
            .unwrap();
        (m.line, m.unlinked)
    };
    assert_eq!(
        lifted(&[]),
        (
            "- [ ] dodgeball menu polish #low".into(),
            Some("ar-9".into())
        )
    );
    assert_eq!(
        lifted(&["ar-9"]),
        ("- [ ] dodgeball menu polish #low #of/ar-9".into(), None)
    );
}

#[test]
fn a_cross_project_move_lands_on_the_dest_with_no_tag() {
    let m = lift(&w("spawn bug"), None).unwrap().unwrap();
    // The source's tag goes; priority, other tags and the marker stay.
    assert_eq!(
        m.line,
        "- [ ] dodgeball spawn bug #urgent #game <!-- since:2026-10-01 carried:2 -->"
    );
    assert!(
        !m.src.contains("spawn bug"),
        "row must leave SRC:\n{}",
        m.src
    );
    assert!(m.src.contains("- [ ] dodgeball menu polish #low"));
    let open: Vec<_> = sheet::open_rows(&m.dest)
        .into_iter()
        .map(|(_, l)| l)
        .collect();
    assert!(open.contains(&m.line.as_str()), "{}", m.dest);
    assert!(m.dest.contains("- [ ] existing row #high"));
}

#[test]
fn a_cross_project_move_carries_the_rows_detail_lines_and_children() {
    let src = SRC.replace(
        "- [ ] dodgeball spawn bug #v0.4.0 #urgent #game <!-- since:2026-10-01 carried:2 -->\n",
        "- [ ] dodgeball spawn bug #high\n  was: the spawn is off\n  - [ ] a child row\n",
    );
    let m = lift_into(
        &src,
        DEST,
        &w("spawn bug"),
        None,
        Some((1, 2, 0)),
        &HashSet::new(),
    )
    .unwrap()
    .unwrap();
    assert!(
        m.dest.contains(
            "- [ ] dodgeball spawn bug #high\n  was: the spawn is off\n  - [ ] a child row\n"
        ),
        "{}",
        m.dest
    );
    assert!(
        !m.src.contains("spawn") && !m.src.contains("child row"),
        "{}",
        m.src
    );
    assert!(
        m.src
            .contains("- [ ] playground thing #high\n- [ ] dodgeball menu polish #low\n"),
        "{}",
        m.src
    );
}

#[test]
fn a_cross_project_move_with_to_is_aimed_at_that_release() {
    let m = lift(&w("spawn"), Some((1, 3, 0))).unwrap().unwrap();
    // #urgent is only legal in the open version, the same rule the same-sheet move applies.
    assert_eq!(
        m.line,
        "- [ ] dodgeball spawn bug #game #high #v1.3.0 <!-- since:2026-10-01 carried:2 -->"
    );
    assert!(m.dest.lines().any(|l| l == m.line), "{}", m.dest);
}

// The source search spans every release, as the same-sheet move's does.
#[test]
fn a_cross_project_move_finds_a_row_aimed_later_on_the_source() {
    let m = lift(&w("netcode"), None).unwrap().unwrap();
    assert_eq!(m.line, "- [ ] dodgeball netcode #high");
}

#[test]
fn a_cross_project_move_refuses_a_dest_with_no_section() {
    let prose = "# prose only\n\nnothing here\n";
    assert!(lift_into(SRC, prose, &w("spawn"), None, None, &HashSet::new()).is_err());
}

#[test]
fn a_cross_project_move_with_no_match_is_none() {
    assert!(lift(&w("no such row"), None).unwrap().is_none());
    // A closed row is not movable.
    let closed = SRC.replace("- [ ] dodgeball menu", "- [x] dodgeball menu");
    assert!(lift_into(
        &closed,
        DEST,
        &w("menu polish"),
        None,
        None,
        &HashSet::new()
    )
    .unwrap()
    .is_none());
}

#[test]
fn row_ids_reads_both_sheets_and_their_version_notes() {
    let d = scratch("ids");
    fs::create_dir_all(d.join("agent/versions")).unwrap();
    fs::write(d.join("README.md"), "## Tasks\n- [ ] a <!-- id:hc-1 -->\n").unwrap();
    fs::write(
        d.join("agent/README.md"),
        "## Tasks\n- [ ] b <!-- id:hc-2 -->\n",
    )
    .unwrap();
    fs::write(
        d.join("agent/versions/v0.1.0.md"),
        "## Tasks\n- [x] c <!-- id:hc-3 -->\n",
    )
    .unwrap();
    let mut ids: Vec<_> = row_ids(&d).into_iter().collect();
    ids.sort();
    assert_eq!(ids, ["hc-1", "hc-2", "hc-3"]);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn transfer_writes_both_sheets() {
    let d = scratch("ok");
    let (s, t) = (d.join("src.md"), d.join("dest.md"));
    fs::write(&s, SRC).unwrap();
    fs::write(&t, DEST).unwrap();
    let m = plan_move(&s, &t, &w("spawn"), None, &HashSet::new())
        .unwrap()
        .unwrap();
    transfer(&s, &t, &m).unwrap();
    // Written swept: the same rows as returned, laid out in sections.
    let (src, dest) = (
        fs::read_to_string(&s).unwrap(),
        fs::read_to_string(&t).unwrap(),
    );
    let open = |c: &str| {
        let mut v: Vec<String> = c
            .lines()
            .filter(|l| md::is_open_task(l) && !md::is_empty_unchecked(l))
            .map(md::task_text)
            .collect();
        v.sort();
        v
    };
    assert_eq!(open(&src), open(&m.src));
    assert_eq!(open(&dest), open(&m.dest));
    assert!(!src.contains("spawn") && dest.contains("spawn"));
    let _ = fs::remove_dir_all(&d);
}

// Every refusal must leave both sheets byte-identical.
#[test]
fn plan_move_refusals_write_nothing() {
    let d = scratch("refuse");
    let (s, t) = (d.join("src.md"), d.join("dest.md"));
    fs::write(&s, SRC).unwrap();
    fs::write(&t, DEST).unwrap();
    let same = plan_move(&s, &s, &w("spawn"), None, &HashSet::new())
        .unwrap_err()
        .to_string();
    assert!(same.contains("same sheet"), "{same}");
    assert!(plan_move(&s, &t, &w("spawn"), Some("next"), &HashSet::new()).is_err());
    assert!(plan_move(&s, &t, &w("no such row"), None, &HashSet::new())
        .unwrap()
        .is_none());
    assert_eq!(fs::read_to_string(&s).unwrap(), SRC);
    assert_eq!(fs::read_to_string(&t).unwrap(), DEST);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_same_project_move_keeps_the_row_in_place() {
    let (new, _, line) = retarget(SRC, &w("spawn"), (0, 5, 0), SRC_CUR).unwrap();
    assert_eq!(
        line,
        "- [ ] dodgeball spawn bug #game #high #v0.5.0 <!-- since:2026-10-01 carried:2 -->"
    );
    assert_eq!(
            new,
            "# unity-playground\nVersion: v0.4.0\n\n## Tasks\n- [ ] playground thing #high\n- [ ] dodgeball spawn bug #game #high #v0.5.0 <!-- since:2026-10-01 carried:2 -->\n- [ ] dodgeball menu polish #low\n- [ ] dodgeball netcode #v0.5.0 #high\n"
        );
}

// `start` sets and `unstart` clears; neither flips a row already where it was asked to
// be (lesson 2748: a toggle run twice undid the first start).
#[test]
fn start_sets_and_never_toggles() {
    let (out, _) = md::edit_first_in_section(
        SHEET,
        sheet::TASKS,
        |l| is_match(l, "first"),
        |l| Some(started(l, None)),
    )
    .unwrap();
    assert!(out.contains("- [/] first task"));
    assert!(md::is_in_progress("- [/] a") && !md::is_in_progress("- [ ] a"));
}

// The join between a queue item and its row: the first start gives the row its id, and
// a row that already has one keeps it.
#[test]
fn a_row_going_to_started_gets_its_id_once() {
    let line = started("- [ ] fix(a): thing #high", Some("ar-7"));
    assert_eq!(line, "- [/] fix(a): thing #high <!-- id:ar-7 -->");
    let back = md::set_checkbox(&line, ' ');
    assert_eq!(
        started(&back, Some("ar-8")),
        "- [/] fix(a): thing #high <!-- id:ar-7 -->"
    );
    assert_eq!(
        started("- [ ] a <!-- carried:1 -->", Some("ar-9")),
        "- [/] a <!-- carried:1 id:ar-9 -->"
    );
    // No code, no id: the row still starts, and the caller decides what that means.
    assert_eq!(started("- [ ] a", None), "- [/] a");
}

#[test]
fn a_lane_move_keeps_the_id_release_parent_and_details_and_adds_the_new_ones() {
    let src = "# demo\nVersion: v0.4.0\n\n## Tasks\n- [ ] fix(api): the bug #v0.5.0 #of/dm-1 <!-- id:dm-7 -->\n  goal: it works\n- [ ] other row <!-- id:dm-8 -->\n";
    let dest =
        "# demo - agent board\nVersion: v0.4.0\n\n## Tasks\n- [ ] agent row <!-- id:dm-9 -->\n";
    let m = lift_lane(
        src,
        dest,
        &w("dm-7"),
        Lane::Human,
        &["capability: physical".into()],
    )
    .unwrap()
    .unwrap();
    // a row aimed at a later release keeps that aim on the other lane
    assert_eq!(
        m.line,
        "- [ ] fix(api): the bug #v0.5.0 #of/dm-1 <!-- id:dm-7 -->"
    );
    assert!(m
        .dest
        .contains("<!-- id:dm-7 -->\n  goal: it works\n  capability: physical\n"));
    assert!(!m.src.contains("dm-7") && !m.src.contains("goal: it works"));
    assert!(m.src.contains("dm-8") && m.dest.contains("dm-9"));
    // negative control: a row the source does not hold moves nothing
    assert!(lift_lane(src, dest, &w("dm-9"), Lane::Human, &[])
        .unwrap()
        .is_none());
}

#[test]
fn a_lane_move_rewrites_an_owner_tag_to_the_new_lane_and_stamps_none() {
    let src = "# demo\nVersion: v0.4.0\n\n## Tasks\n- [ ] fix(api): a #high #owner/agent <!-- id:dm-7 -->\n- [ ] fix(api): b #high <!-- id:dm-8 -->\n";
    let dest = "# demo\nVersion: v0.4.0\n\n## Tasks\n";
    let m = lift_lane(src, dest, &w("dm-7"), Lane::Human, &[])
        .unwrap()
        .unwrap();
    assert_eq!(
        m.line,
        "- [ ] fix(api): a #high #owner/human <!-- id:dm-7 -->"
    );
    // NEGATIVE CONTROL: a row with no owner tag moves as written; the stamp of every row is the migration's.
    let m = lift_lane(src, dest, &w("dm-8"), Lane::Agent, &[])
        .unwrap()
        .unwrap();
    assert_eq!(m.line, "- [ ] fix(api): b #high <!-- id:dm-8 -->");
}

#[test]
fn an_owner_tag_is_human_or_agent_and_a_new_one_replaces_the_old() {
    assert_eq!(tag_token("owner/Agent").unwrap(), "#owner/agent");
    assert_eq!(tag_token("#OWNER/human").unwrap(), "#owner/human");
    // NEGATIVE CONTROL: no other owner is written, so the feed never reads a third lane.
    for bad in ["owner/bob", "owner/", "owner/agents"] {
        assert!(tag_token(bad).is_err(), "{bad}");
    }
    let row = "- [ ] fix(a): b #high #owner/agent <!-- id:dm-1 -->";
    assert_eq!(
        retag(row, &["#owner/human".into()], &[]),
        "- [ ] fix(a): b #high #owner/human <!-- id:dm-1 -->"
    );
    // Another tag leaves the owner as it was.
    let low = retag(row, &["#low".into()], &[]);
    assert!(
        low.contains("#owner/agent") && !low.contains("#high"),
        "{low}"
    );
    // The word doctor names as no owner can still be taken off.
    let bob = untag_token("owner/bob").unwrap();
    assert_eq!(
        retag("- [ ] fix(a): b #owner/bob <!-- id:dm-1 -->", &[], &[bob]),
        "- [ ] fix(a): b <!-- id:dm-1 -->"
    );
}
