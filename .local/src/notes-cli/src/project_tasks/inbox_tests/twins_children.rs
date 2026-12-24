use super::*;

#[test]
fn a_sibling_of_the_same_session_is_no_near_twin_but_a_real_twin_still_is() {
    let ci = "fix(ci): focus pass over the 65 CI rows, reds first #high";
    let notes =
        "fix(notes): focus pass over the 32 notes rows, reds first #high #why/runtime-fault";
    assert_eq!(
        super::super::near_twin(SIBLINGS, ci, None)
            .and_then(md::row_id)
            .as_deref(),
        Some("ar-5776"),
        "the fold ar-5824 saw: from no origin the CI pass reads as the notes pass's twin"
    );
    let line = "#agent #from/ar-5604 fix(ci): focus pass, CI: 65 rows, reds first #high";
    assert!(
        super::super::near_twin(SIBLINGS, ci, Some(line)).is_none(),
        "a sibling from the same item is its own row"
    );
    assert!(twin_id(SIBLINGS, ci, Some(line)).is_none());
    // NEGATIVE CONTROLS: a near copy from another item still folds; so does the same row
    // filed twice by the same session (an exact twin), and a line the session sent again in
    // the same words, whatever the row was re-scoped to.
    let other = "#agent #from/ar-9999 fix(ci): focus pass, CI: 65 rows, reds first #high";
    let again = "#agent #from/ar-5604 fix(notes): focus pass, notes: 32 rows, reds first #normal";
    let id = |text: &str, from: &str| twin_id(SIBLINGS, text, Some(from));
    assert_eq!(id(ci, other).as_deref(), Some("ar-5776"));
    assert_eq!(id(notes, line).as_deref(), Some("ar-5776"));
    assert_eq!(
        id(
            "fix(docs): reds first, focus pass over the 32 notes rows",
            again
        )
        .as_deref(),
        Some("ar-5776")
    );
}

#[test]
fn similar_lists_no_sibling_of_the_lines_own_item() {
    let ids = |text: &str| -> Vec<String> {
        similar(SIBLINGS, text, 10)
            .into_iter()
            .filter_map(|(_, l)| md::row_id(l))
            .collect()
    };
    assert!(
        ids("#agent #from/ar-5604 fix(ci): focus pass, CI: 65 rows, reds first #high").is_empty(),
        "the model is shown no sibling to call a dup"
    );
    assert_eq!(
        ids("#agent #from/ar-1 fix(ci): focus pass, CI: 65 rows, reds first #high"),
        ["ar-5776", "ar-5813"],
        "another session's line still sees both"
    );
}

#[test]
fn a_row_the_line_waits_on_is_no_twin_and_is_not_listed() {
    let row = "chore(notes): focus pass over the 32 notes rows, reds first";
    let board = format!("## Tasks\n- [ ] {row} <!-- id:ar-5776 -->\n");
    let near = "chore(notes): reds first, focus pass over the 32 notes rows";
    let listed = |text: &str| !similar(&board, text, 10).is_empty();
    // the gate on the filed text, or only on the line it came from; a gate's id reads in any case
    for gated in [
        format!("{near} #after/ar-5776"),
        format!("{near} #after/AR-5776"),
    ] {
        assert!(twin_id(&board, &gated, None).is_none(), "{gated}");
        assert!(twin_id(&board, near, Some(&gated)).is_none(), "{gated}");
        assert!(!listed(&gated), "{gated}");
    }
    // NEGATIVE CONTROLS: no gate, and a gate on another row (one whose id only starts the same)
    for other in [
        near.to_string(),
        format!("{near} #after/ar-57"),
        format!("{near} #after/ar-57761"),
    ] {
        assert_eq!(
            twin_id(&board, &other, Some(&other)).as_deref(),
            Some("ar-5776"),
            "{other}"
        );
        assert!(listed(&other), "{other}");
    }
}

#[test]
fn similar_ranks_open_rows_by_shared_title_words_and_skips_closed_and_unrelated_ones() {
    let board = "## Tasks\n\
- [ ] fix(ui): the pause menu flickers on resume <!-- id:sc-1 -->\n\
- [ ] fix(ui): the pause menu flickers on load screen <!-- id:sc-2 -->\n\
- [ ] feat(ui): the pause menu flickers on resume <!-- id:sc-3 -->\n\
- [ ] fix(audio): gun sound plays late <!-- id:sc-4 -->\n\
- [x] fix(ui): pause menu flickers on resume closed <!-- id:sc-5 -->\n";
    let hits = similar(
        board,
        "fix(ui): the pause menu flickers on resume #from/abc",
        10,
    );
    let ids: Vec<String> = hits.iter().map(|(_, l)| md::row_id(l).unwrap()).collect();
    // the same type(area) wins a tie; the audio row shares no word; the closed row is out
    assert_eq!(ids, ["sc-1", "sc-3", "sc-2"], "{hits:?}");
    assert_eq!(hits[0].0, 100);
    assert_eq!(
        similar(board, "fix(ui): pause menu flickers on resume", 2).len(),
        2
    );
    assert!(similar(board, "chore(x): zzz", 10).is_empty());
    // a row the writer refuses as a near-duplicate is one it ranks
    assert!(near_twin(board, "fix(ui): pause menu flickers on resume").is_some());
}

#[test]
fn an_epic_shortlist_shows_an_open_epic_that_five_rows_outrank_and_the_plan_serving_it() {
    let (sheet, plans) = crowded();
    let text = "epic(ui): a lobby the player can open with friends";
    let hits = shortlist(&sheet, &plans, text);
    let got = kinds(&hits);
    // five rows fill the row slots, so lb-9 ranks below them and shows in its own slot
    assert_eq!(
        got.iter().filter(|g| g.1 == Kind::Row).count(),
        SHORTLIST_TOP
    );
    assert!(got.contains(&("lb-9".into(), Kind::Epic)), "{got:?}");
    // the live plan serving lb-9 names it; a closed epic's plan, a story's and another
    // board's do not show, and neither does a standing epic
    assert!(got.contains(&("lb-9".into(), Kind::Plan)), "{got:?}");
    assert_eq!(
        got.iter().filter(|g| g.1 == Kind::Plan).count(),
        1,
        "{got:?}"
    );
    for id in ["lb-10", "lb-11", "zz-4"] {
        assert!(got.iter().all(|g| g.0 != id), "{id}: {got:?}");
    }
    let plan = hits.iter().find(|h| h.kind == Kind::Plan).unwrap();
    assert!(
        plan.text.starts_with("plan _live/a.md serves lb-9: "),
        "{}",
        plan.text
    );
    assert!(plan.lane == Lane::Human);
    // with no plans, the epic still shows
    assert!(kinds(&shortlist(&sheet, &[], text)).contains(&("lb-9".into(), Kind::Epic)));
}

#[test]
fn a_shortlist_for_a_row_that_is_no_epic_is_the_top_rows_of_both_lanes_as_before() {
    let (sheet, plans) = crowded();
    let text = "feat(ui): a lobby the player can open with friends";
    let hits = shortlist(&sheet, &plans, text);
    // what the shortlist listed before epics had slots: each lane's top rows, merged best first
    let mut before: Vec<(usize, String)> = similar(&sheet, text, SHORTLIST_TOP)
        .into_iter()
        .map(|(pct, r)| (pct, md::row_id(r).unwrap()))
        .collect();
    before.sort_by_key(|h| std::cmp::Reverse(h.0));
    before.truncate(SHORTLIST_TOP);
    let got: Vec<(usize, String)> = hits
        .iter()
        .map(|h| (h.pct, h.id.clone().unwrap()))
        .collect();
    assert_eq!(got, before);
    assert!(hits.iter().all(|h| h.kind == Kind::Row));
}

#[test]
fn an_untyped_filing_and_a_dup_of_no_row_write_nothing() {
    let v = vault(
        "refuse",
        "- the gun sound is off\n",
        "- [ ] fix(ui): menu <!-- id:sc-4 -->\n",
    );
    let before = v.read();
    let pick = Pick::new("gun", false).unwrap();
    assert!(file(&v.p, &v.log, "scratch", &pick, &rows(&["gun sound"])).is_err());
    // a retired priority, and no --as on a line that is not typed yet
    for bad in [&["fix(audio): gun sound #medium"][..], &[]] {
        assert!(file(&v.p, &v.log, "scratch", &pick, &rows(bad)).is_err());
    }
    let dup = |id: &str| Filing {
        project: None,
        lane: Lane::Human,
        want: None,
        why: None,
        how: How::Dup(id.into()),
    };
    assert!(file(&v.p, &v.log, "scratch", &pick, &dup("sc-9")).is_err());
    assert_eq!(v.read(), before);

    file(&v.p, &v.log, "scratch", &pick, &dup("sc-4")).unwrap();
    let s = v.read();
    assert!(
        s.contains("- [ ] fix(ui): menu <!-- id:sc-4 -->\n  was: the gun sound is off\n"),
        "{s}"
    );
    assert!(!s.split("## Tasks").next().unwrap().contains("gun"), "{s}");
}

#[test]
fn a_filed_row_that_twins_an_open_row_joins_it_and_files_nothing() {
    let open_rows = |s: &str| {
        s.lines()
            .filter(|l| l.starts_with("- [ ] ") && l.trim_end() != "- [ ]")
            .count()
    };
    let v = vault(
        "twinfile",
        "- the gun sound plays late #from/s1\n- a pause menu is wanted\n",
        "- [ ] fix(audio): the gun sound plays late on the second shot <!-- id:sc-4 -->\n",
    );
    let pick = Pick::new("gun sound", false).unwrap();
    // The model's reworded row: same type, nearly the same title words.
    let rc = file(
        &v.p,
        &v.log,
        "scratch",
        &pick,
        &rows(&["fix(audio): gun sound plays late on the second shot #low"]),
    )
    .unwrap();
    assert_eq!(rc, 0);
    let s = v.read();
    assert_eq!(open_rows(&s), 1, "no second row:\n{s}");
    assert!(
        s.contains("<!-- id:sc-4 -->\n  was: the gun sound plays late #from/s1\n"),
        "the words joined the open row:\n{s}"
    );
    assert!(!s.split("## Tasks").next().unwrap().contains("gun"), "{s}");
    let today = chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let ev = crate::ingest::on_day(&v.p, &today);
    assert_eq!(
        (ev[0].action.as_str(), ev[0].id.as_deref()),
        ("dup", Some("sc-4"))
    );

    // A row that twins nothing is still filed, next to the twin that was not.
    let pick = Pick::new("pause menu", false).unwrap();
    file(
        &v.p,
        &v.log,
        "scratch",
        &pick,
        &rows(&["feat(ui): a pause menu with resume and quit #low"]),
    )
    .unwrap();
    assert_eq!(open_rows(&v.read()), 2, "{}", v.read());
}

#[test]
fn a_want_that_joins_an_open_twin_marks_the_twin_requested() {
    let v = vault("wanttwin", "", "");
    fs::write(
        v.sheet(),
        "# scratch\n\n## Tasks\n- [ ] fix(audio): the gun sound is off #size/s #owner/agent <!-- id:sc-1 -->\n",
    )
    .unwrap();
    let agent = || v.read();
    let add_as = |text: &str, want: Option<&str>| {
        add(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            want,
            Lane::Agent,
            &Writer::human(),
        )
        .unwrap()
    };
    // No channel: the twin is refused and left as it is.
    assert_eq!(add_as("fix(audio): the gun sound is off", None), 3);
    assert!(!agent().contains("#requested"), "{}", agent());
    // A want: still refused (exit 3), and the open row now carries the human's mark, once.
    assert_eq!(add_as("fix(audio): the gun sound is off", Some("human")), 3);
    assert_eq!(add_as("fix(audio): the gun sound is off", Some("human")), 3);
    let s = agent();
    assert_eq!(s.matches("#requested").count(), 1, "{s}");
    let ing = fs::read_to_string(crate::ingest::path(&v.p)).unwrap_or_default();
    assert!(
        ing.contains(r#""action":"dup""#) && ing.contains(r#""id":"sc-1""#),
        "{ing}"
    );
    assert!(
        s.lines()
            .any(|l| l.contains("sc-1") && l.contains("#requested")),
        "{s}"
    );
}

#[test]
fn a_want_is_stamped_by_the_writer_and_its_channel_recorded() {
    let v = vault("want", "- the gun sound is off #agent\n", "");
    let agent = || v.read();
    let ingest = || fs::read_to_string(crate::ingest::path(&v.p)).unwrap_or_default();
    let add_as = |text: &str, want: Option<&str>| {
        add(
            &v.p,
            &v.log,
            "scratch",
            text,
            &brief(),
            None,
            want,
            Lane::Agent,
            &Writer::human(),
        )
    };
    // A bad channel writes nothing; no channel is no stamp.
    assert!(add_as("fix(audio): a #size/s", Some("shout")).is_err());
    add_as("fix(audio): b #size/s", None).unwrap();
    add_as("fix(audio): c #size/s", Some("voice")).unwrap();
    let s = agent();
    assert!(!s.contains("a #size"), "{s}");
    let row = |w: &str| s.lines().find(|l| l.contains(w)).unwrap().to_string();
    assert!(!row("audio): b").contains("#requested"), "{s}");
    assert!(row("audio): c").contains("#requested"), "{s}");
    assert!(ingest().contains(r#""want":"voice""#), "{}", ingest());
    assert!(!ingest().contains(r#""origin""#), "{}", ingest());
    // A named writer is recorded as the row's origin, so a reader tells a story row apart.
    let story = Writer {
        name: Some(crate::ingest::ORIGIN_STORY.into()),
        ..Writer::human()
    };
    add(
        &v.p,
        &v.log,
        "scratch",
        "fix(audio): s #size/s",
        &brief(),
        None,
        None,
        Lane::Agent,
        &story,
    )
    .unwrap();
    let line = |w: &str| {
        ingest()
            .lines()
            .find(|l| l.contains(w))
            .unwrap()
            .to_string()
    };
    assert!(
        line("audio): s").contains(r#""origin":"agent-queue""#),
        "{}",
        ingest()
    );
    // File: the line's words stay as `was:`, each row is stamped, the channel is recorded.
    let pick = Pick::new("gun sound", false).unwrap();
    let mut how = briefed_rows(&["fix(audio): d #size/s", "fix(audio): e #size/s"]);
    how.want = Some("outbox");
    file(&v.p, &v.log, "scratch", &pick, &how).unwrap();
    let s = agent();
    for w in ["audio): d", "audio): e"] {
        assert!(
            s.lines().any(|l| l.contains(w) && l.contains("#requested")),
            "{s}"
        );
    }
    assert!(s.contains("was: the gun sound is off"), "{s}");
    assert!(ingest().contains(r#""want":"outbox""#), "{}", ingest());
}

#[test]
fn an_agent_tag_files_a_row_owned_by_the_agent_without_the_tag() {
    let v = vault(
        "agenttag",
        "- [ ] chore(build): drop the old cache #agent #low\n- ci is slow on mac #agent\n",
        "",
    );
    let pick = Pick::new("old cache", false).unwrap();
    file(&v.p, &v.log, "scratch", &pick, &briefed_rows(&[])).unwrap();
    let pick = Pick::new("ci is slow", false).unwrap();
    let as_rows = briefed_rows(&["perf(ci): the mac runs are slow #agent #size/s"]);
    file(&v.p, &v.log, "scratch", &pick, &as_rows).unwrap();
    let agent = v.read();
    let inbox = agent.split("## Tasks").next().unwrap();
    assert!(
        !inbox.contains("old cache") && !inbox.contains("slow"),
        "{agent}"
    );
    let row = |w: &str| agent.lines().find(|l| l.contains(w)).unwrap().to_string();
    assert!(
        row("old cache").starts_with("- [ ] chore(build): drop the old cache "),
        "{agent}"
    );
    assert!(
        row("mac runs").starts_with("- [ ] perf(ci): the mac runs are slow "),
        "{agent}"
    );
    assert!(agent.contains("was: ci is slow on mac #agent"), "{agent}");
    assert!(
        !row("old cache").contains("#agent") && !row("mac runs").contains("#agent"),
        "{agent}"
    );
    // `#agent` means `--owner agent`: each row it filed names its owner.
    assert!(
        row("old cache").contains("#owner/agent") && row("mac runs").contains("#owner/agent"),
        "{agent}"
    );
}

#[test]
fn a_typed_line_with_no_as_is_filed_as_written() {
    let v = vault(
        "asis",
        "- [ ] chore(build): drop the old cache #low
",
        "",
    );
    let pick = Pick::new("old cache", false).unwrap();
    file(&v.p, &v.log, "scratch", &pick, &rows(&[])).unwrap();
    let s = v.read();
    let (inbox, tasks) = s.split_once("## Tasks").unwrap();
    assert!(!inbox.contains("old cache"), "{s}");
    let row = tasks.lines().find(|l| l.contains("old cache")).unwrap();
    assert!(
        row.starts_with("- [ ] chore(build): drop the old cache"),
        "{row}"
    );
    assert!(filed_on(row).is_some(), "{row}");
    assert!(!s.contains("was:"), "{s}");
}

#[test]
fn a_was_rewrite_keeps_the_old_words_tags_and_stamps_and_refuses_untyped_or_unchanged_text() {
    let v = vault(
            "was",
            "",
            "- [ ] the menu flickers on resize #1469 #requested #tier/3 #size/m #high #c1026 <!-- id:sc-4 -->\n  - seen on the deck\n",
        );
    let before = v.read();
    let pick = Pick::new("sc-4", false).unwrap();
    let edit = |t: &str| {
        retext(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            Some(t),
            None,
            &[],
            true,
            None,
            Lane::Human,
            &Writer::of(None, None, None, None, &[], false),
        )
    };
    assert!(edit("make the menu stop flickering").is_err());
    assert_eq!(v.read(), before, "an untyped rewrite wrote nothing");
    assert_eq!(
        edit("fix(ui): the menu flickers on resize #size/s").unwrap(),
        0
    );
    let s = v.read();
    let row = s.lines().find(|l| l.contains("id:sc-4")).unwrap();
    assert!(
        row.starts_with("- [ ] fix(ui): the menu flickers on resize #size/s #requested #tier/3"),
        "{row}"
    );
    assert!(!row.contains("#size/m") && !row.contains("#1469"), "{row}");
    assert!(row.contains("#high") && row.contains("#c1026"), "{row}");
    assert!(
            s.contains("  - seen on the deck\n  was: the menu flickers on resize #1469 #requested #tier/3 #size/m\n"),
            "{s}"
        );

    // the same words again are no rewrite: no second was line
    assert_eq!(
        edit("fix(ui): the menu flickers on resize #size/m").unwrap(),
        0
    );
    assert_eq!(
        v.read(),
        s,
        "a rewrite to the row's own words wrote nothing"
    );
}

#[test]
fn a_text_edit_of_a_gated_row_keeps_its_ask_gate() {
    // `edit --text` is the path fleet-bench's reopen of a red takes (ar-3624).
    let v = vault(
        "gatekeep",
        "",
        "- [ ] check(watch): x tripped #size/s #c1119 #high #ask/dU3Ev0/a/b <!-- id:sc-7 -->\n",
    );
    let rc = retext(
        &v.p,
        &v.log,
        "scratch",
        &Pick::new("sc-7", false).unwrap(),
        Some("check(watch): x tripped, why: y #size/s"),
        None,
        &[],
        false,
        None,
        Lane::Human,
        &Writer::of(None, None, None, None, &[], false),
    )
    .unwrap();
    assert_eq!(rc, 0);
    let s = v.read();
    let row = s.lines().find(|l| l.contains("id:sc-7")).unwrap();
    assert!(
        row.contains("why: y") && row.contains("#ask/dU3Ev0/a/b") && row.contains("#high"),
        "{row}"
    );
}

#[test]
fn a_was_rewrite_over_80_chars_is_cut_at_a_word_with_the_whole_title_on_a_full_line() {
    let v = vault(
        "wasfull",
        "",
        "- [ ] the menu flickers #requested #size/m #c1026 <!-- id:sc-5 -->\n",
    );
    let pick = Pick::new("sc-5", false).unwrap();
    let title = format!(
        "{} {}",
        "word ".repeat(17).trim_end(),
        "tail ".repeat(5).trim_end()
    );
    assert!(title.chars().count() > projects::TITLE_MAX);
    let long = format!("fix(ui): {title} #size/s");
    let rc = retext(
        &v.p,
        &v.log,
        "scratch",
        &pick,
        Some(&long),
        None,
        &[],
        true,
        None,
        Lane::Human,
        &Writer::of(None, None, None, None, &[], false),
    )
    .unwrap();
    assert_eq!(rc, 0);
    let s = v.read();
    let row = s.lines().find(|l| l.contains("id:sc-5")).unwrap();
    assert!(
        projects::row_title(row).chars().count() <= projects::TITLE_MAX,
        "{row}"
    );
    assert!(row.starts_with("- [ ] fix(ui): word word"), "{row}");
    assert!(
        row.contains("#size/s") && row.contains("#requested"),
        "{row}"
    );
    assert!(row.contains("#c1026") && !row.contains("tail"), "{row}");
    let was = s.find("  was: the menu flickers").expect("was line");
    let full = s.find(&format!("  full: {title}\n")).expect("full line");
    assert!(was < full, "{s}");
}

#[test]
fn a_was_rewrite_title_with_no_space_in_80_chars_is_cut_hard() {
    let (t, full) = fit_title(&format!("fix(ui): {} #size/s", "x".repeat(100)));
    assert_eq!(t, format!("fix(ui): {} #size/s", "x".repeat(80)));
    assert_eq!(full.as_deref(), Some("x".repeat(100).as_str()));
}

#[test]
fn a_was_rewrite_title_whose_80th_char_ends_a_word_keeps_that_word() {
    let title = format!("{} more", "x".repeat(80));
    let (t, _) = fit_title(&format!("fix(ui): {title}"));
    assert_eq!(t, format!("fix(ui): {}", "x".repeat(80)));
}

#[test]
fn a_was_rewrite_title_that_fits_is_left_alone() {
    let (t, full) = fit_title("fix(ui): short title #size/s");
    assert_eq!(t, "fix(ui): short title #size/s");
    assert!(full.is_none());
}

#[test]
fn start_and_unstart_leave_a_row_already_there_unchanged() {
    let v = vault("setonly", "", "- [ ] fix(ui): flicker <!-- id:sc-1 -->\n");
    let one = Pick::Id("sc-1".into());
    start(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    let once = v.read();
    assert!(once.contains("- [/] fix(ui): flicker"), "{once}");
    start(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    assert_eq!(v.read(), once, "a second start is a no-op, not an unstart");
    unstart(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    unstart(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    assert!(v.read().contains("- [ ] fix(ui): flicker"), "{}", v.read());
    let ev: Vec<String> = crate::ingest::all(&v.p)
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(ev, ["started", "unstarted"], "a no-op writes no event");
}

// The row records the queue: `run` marks the item started, `start` (a requeue), `unstart`
// and `done` take the mark off again, and a second `run` writes nothing.
#[test]
fn run_marks_a_started_row_and_start_unstart_and_done_clear_it() {
    let v = vault("runmark", "", "- [ ] fix(ui): flicker <!-- id:sc-1 -->\n");
    let one = Pick::Id("sc-1".into());
    let today = chrono::Local::now().format("%m%d").to_string();
    run(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    let ran = v.read();
    assert!(
        ran.contains(&format!(
            "- [/] fix(ui): flicker <!-- id:sc-1 run:{today} -->"
        )),
        "{ran}"
    );
    assert!(ran.find("### Now") < ran.find("fix(ui): flicker"), "{ran}");
    run(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    assert_eq!(v.read(), ran, "a second run is a no-op");
    start(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    let queued = v.read();
    assert!(
        queued.contains("- [/] fix(ui): flicker <!-- id:sc-1 -->"),
        "{queued}"
    );
    assert!(
        queued.contains("### Next up") && !queued.contains("### Now"),
        "{queued}"
    );
    run(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    unstart(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    assert!(
        v.read().contains("- [ ] fix(ui): flicker <!-- id:sc-1 -->"),
        "{}",
        v.read()
    );
    run(&v.p, &v.log, "scratch", &one, Lane::Human).unwrap();
    assert_eq!(
        closed("- [/] a <!-- id:sc-1 run:1109 -->"),
        "- [x] a <!-- id:sc-1 -->"
    );
    assert_eq!(closed("- [/] a <!-- run:1109 -->"), "- [x] a");
}

// A row added with no priority stays untagged: it is untriaged, and a default would hide it.
#[test]
fn add_writes_no_default_priority() {
    let v = vault("addprio", "", "");
    for t in ["fix(ui): new thing", "fix(ui): hot #urgent"] {
        add(
            &v.p,
            &v.log,
            "scratch",
            t,
            &[],
            None,
            None,
            Lane::Human,
            &Writer::human(),
        )
        .unwrap();
    }
    let out = v.read();
    assert!(!out.contains("new thing #high"), "{out}");
    assert!(
        out.contains("fix(ui): hot") && out.contains("#urgent"),
        "{out}"
    );
}

// nc-47: words on two open rows act on neither; the error names both ids.
#[test]
fn ambiguous_words_are_refused_with_every_id() {
    let v = vault(
        "ambig",
        "",
        "- [ ] fix(ui): menu flicker <!-- id:sc-1 -->\n- [ ] fix(ui): menu lag <!-- id:sc-2 -->\n",
    );
    let err = Pick::new("menu", false)
        .unwrap()
        .resolve_in(&v.sheet())
        .unwrap_err()
        .to_string();
    assert!(err.contains("sc-1") && err.contains("sc-2"), "{err}");
    assert!(
        Pick::new("flicker", false)
            .unwrap()
            .resolve_in(&v.sheet())
            .is_ok(),
        "one hit is fine"
    );
    // A row whose whole words are the query is picked over a longer one containing them.
    let v = vault(
        "ambig2",
        "",
        "- [ ] fix(ui): menu\n- [ ] fix(ui): menu lag\n",
    );
    let pick = Pick::new("fix(ui): menu", false)
        .unwrap()
        .resolve_in(&v.sheet())
        .unwrap();
    assert_eq!(pick, Pick::Exact("- [ ] fix(ui): menu".into()));
}

// ar-5374: a dup's children carry its work, so they move to the row it duplicates; a dup of
// its own descendant is the loop the cut made of ucp-2654 and ucp-652, refused by name.
#[test]
fn a_dup_moves_its_open_children_onto_the_kept_row_and_refuses_a_loop() {
    let v = vault("dup-kids", "", TREE);
    let one = Pick::Id("sc-1".into());
    let go = |dup: &str, kids: Option<&Children>| {
        drop(
            &v.p,
            &v.log,
            "scratch",
            &one,
            None,
            Some(dup),
            Lane::Human,
            kids,
        )
    };
    let before = v.read();
    let err = go("sc-3", None).unwrap_err().to_string();
    assert!(err.contains("sc-1 -> sc-2 -> sc-3"), "{err}");
    let err = go("sc-9", None).unwrap_err().to_string();
    assert!(err.contains("sc-9 has no row"), "{err}");
    assert_eq!(v.read(), before, "a refusal writes nothing");

    assert_eq!(go("sc-4", None).unwrap(), 0);
    assert!(row_of(&v, "sc-1").contains("dup:sc-4"), "{}", v.read());
    let kid = row_of(&v, "sc-2");
    assert!(
        kid.starts_with("- [ ]") && kid.contains("#of/sc-4"),
        "{kid}"
    );
    assert!(!kid.contains("#of/sc-1"), "{kid}");
    assert!(
        row_of(&v, "sc-3").contains("#of/sc-2"),
        "a grandchild keeps its parent"
    );
}

// ar-6522: a move to another project leaves the row's open children on its source sheet, where no
// row may name a parent on the destination (ucp-2670 stayed under ucp-2590, which was then
// dup-closed on unity-core). A bare move over them is refused, and a refusal of the move itself
// comes before any child is written.
#[test]
fn a_move_to_another_project_settles_the_children_it_leaves() {
    let v = vault("move-kids", "", TREE);
    let other = v.root.join("projects/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("summary.md"), "# other\n").unwrap();
    fs::write(other.join("README.md"), "# other\nVersion: v0.1.0\n").unwrap();
    let two = Pick::Id("sc-2".into());
    let writer = Writer::of(None, None, None, None, &[], false);
    let mv = |kids: Option<&Children>| {
        move_to_project(
            &v.p,
            &v.log,
            "scratch",
            "other",
            &two,
            None,
            Lane::Human,
            &writer,
            kids,
        )
    };
    let onto = Children::Onto("sc-4".into());
    let before = v.read();
    let err = mv(Some(&onto)).unwrap_err().to_string();
    assert!(err.contains("## Tasks"), "{err}");
    assert_eq!(v.read(), before, "a refused move writes no child");

    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n",
    )
    .unwrap();
    let err = mv(None).unwrap_err().to_string();
    assert!(
        err.contains("sc-3") && err.contains("--children drop") && err.contains("--children <id>"),
        "{err}"
    );
    assert_eq!(v.read(), before, "a refusal writes nothing");

    let settle = |v: &Vault, kids: &Children| {
        settle_left_children(&v.p, &v.log, "scratch", "other", &two, Some(kids))
    };
    settle(&v, &onto).unwrap();
    let kid = row_of(&v, "sc-3");
    assert!(
        kid.starts_with("- [ ]") && kid.contains("#of/sc-4"),
        "{kid}"
    );
    assert!(!kid.contains("#of/sc-2"), "{kid}");

    let w = vault("move-kids-drop", "", TREE);
    settle(&w, &Children::Close).unwrap();
    let kid = row_of(&w, "sc-3");
    assert!(
        kid.starts_with("- [x]") && kid.contains("dropped: its parent moved to other"),
        "{kid}"
    );
    assert!(
        row_of(&w, "sc-2").starts_with("- [ ]"),
        "the moving row stays open"
    );
}

// NEGATIVE CONTROL: a bare close over open children is refused, naming both ways out.
#[test]
fn a_close_over_open_children_names_both_flags_and_drop_closes_every_one() {
    let v = vault("done-kids", "", TREE);
    let one = Pick::Id("sc-1".into());
    let go = |kids: Option<&Children>| {
        done(
            &v.p,
            &v.log,
            "scratch",
            &one,
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            kids,
        )
    };
    let before = v.read();
    let err = go(None).unwrap_err().to_string();
    assert!(
        err.contains("--children drop") && err.contains("--children <id>"),
        "{err}"
    );
    assert_eq!(v.read(), before, "a refusal writes nothing");

    assert_eq!(go(Some(&Children::Close)).unwrap(), 0);
    for id in ["sc-1", "sc-2", "sc-3"] {
        let row = row_of(&v, id);
        assert!(row.starts_with("- [x]") && row.contains("pr:7"), "{row}");
    }
    assert!(row_of(&v, "sc-4").starts_with("- [ ]"));
}

#[test]
fn a_drop_moves_its_children_where_children_names() {
    let v = vault("drop-kids", "", TREE);
    let one = Pick::Id("sc-1".into());
    let onto = Children::parse("SC-4").unwrap();
    assert!(Children::parse("later").is_err());
    assert_eq!(
        drop(
            &v.p,
            &v.log,
            "scratch",
            &one,
            Some("superseded"),
            None,
            Lane::Human,
            Some(&onto)
        )
        .unwrap(),
        0
    );
    assert!(row_of(&v, "sc-1").contains("dropped: superseded"));
    assert!(row_of(&v, "sc-2").contains("#of/sc-4"), "{}", v.read());
}

// ar-5374: a parent whose children carry its work is done when they are, and an epic is not.
#[test]
fn a_parent_closes_itself_when_its_last_open_child_closes() {
    let v = vault(
        "spent",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] fix(ui): menu sound #high #of/sc-1 <!-- id:sc-3 -->\n\
             - [ ] feat(ui): the pause screen #high <!-- id:sc-4 -->\n\
             - [ ] fix(ui): pause blinks #high #of/sc-4 <!-- id:sc-5 -->\n\
             - [ ] epic(ui): a calm menu <!-- id:sc-6 -->\n\
             - [ ] fix(ui): menu fades #high #of/sc-6 <!-- id:sc-7 -->\n",
    );
    let id = |i: &str| Pick::Id(i.to_string());
    let close = |i: &str| {
        done(
            &v.p,
            &v.log,
            "scratch",
            &id(i),
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap()
    };
    let cut = |i: &str| {
        drop(
            &v.p,
            &v.log,
            "scratch",
            &id(i),
            Some("moot"),
            None,
            Lane::Human,
            None,
        )
        .unwrap()
    };
    close("sc-2");
    assert!(
        row_of(&v, "sc-1").starts_with("- [ ]"),
        "a child is still open"
    );
    cut("sc-3");
    let parent = row_of(&v, "sc-1");
    assert!(
        parent.starts_with("- [x]") && parent.contains("children: sc-2"),
        "{parent}"
    );
    cut("sc-5");
    let parent = row_of(&v, "sc-4");
    assert!(
        parent.starts_with("- [x]") && md::is_dropped(&parent),
        "{parent}"
    );
    close("sc-7");
    assert!(
        row_of(&v, "sc-6").starts_with("- [ ]"),
        "an epic closes on its outcome"
    );
}

// ar-10338: `done ar-9193` also closed its parent ar-9091, read as a text match on the parent's
// `children: ar-9193` stamp. An id query picks only its row; the parent closed because that was
// its last open child. A child close closes a parent only once it is spent, and no other row.
#[test]
fn a_child_closed_by_id_closes_only_its_spent_parent() {
    let v = vault(
        "spent-only",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] fix(ui): menu sound #high #of/sc-1 <!-- id:sc-3 -->\n\
             - [ ] chore(ui): recheck the menu, children: sc-2 #high <!-- id:sc-4 -->\n\
             - [ ] feat(ui): the pause screen #high <!-- id:sc-5 -->\n\
             - [ ] fix(ui): pause blinks #high #of/sc-5 <!-- id:sc-6 -->\n",
    );
    let close = |q: &str| {
        let pick = Pick::new(q, false).unwrap();
        assert_eq!(
            pick,
            Pick::Id(q.to_string()),
            "an id-shaped query is an id pick"
        );
        done(
            &v.p,
            &v.log,
            "scratch",
            &pick,
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap()
    };
    let open = |ids: &[&str]| {
        for id in ids {
            let row = row_of(&v, id);
            assert!(row.starts_with("- [ ]"), "{id} closed: {row}");
        }
    };
    close("sc-2");
    assert!(row_of(&v, "sc-2").starts_with("- [x]"));
    open(&["sc-1", "sc-3", "sc-4", "sc-5", "sc-6"]);
    close("sc-3");
    let parent = row_of(&v, "sc-1");
    assert!(
        parent.starts_with("- [x]")
            && (parent.contains("children: sc-2 sc-3") || parent.contains("children: sc-3 sc-2")),
        "{parent}"
    );
    open(&["sc-4", "sc-5", "sc-6"]);
}

// ar-5834: a parent with work of its own stays open when its last child closes: a human's
// `#requested` row, and rows naming a plan's open phases in title or brief (a brief's
// paragraph break included). Prose that merely says "plan" is no such row.
#[test]
fn a_parent_with_work_of_its_own_stays_open_when_its_last_child_closes() {
    let v = vault(
        "own-work",
        "",
        "- [ ] chore(ci): finish the plan (6 phases left) #requested #high <!-- id:sc-1 -->\n\
             - [ ] fix(ci): step 0 #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] fix(ui): a stuck session (plan wren) #normal <!-- id:sc-3 -->\n\
             - [ ] fix(ui): phase 2 #normal #of/sc-3 <!-- id:sc-4 -->\n\
             - [ ] fix(ui): the pause screen #normal <!-- id:sc-5 -->\n\
             \x20 goal: a calm pause\n\
             \n\
             \x20 Run the open phases of the approved plan in order.\n\
             - [ ] fix(ui): pause blinks #normal #of/sc-5 <!-- id:sc-6 -->\n\
             - [ ] fix(ui): drop the flag (plan to delete in v2) #normal <!-- id:sc-7 -->\n\
             - [ ] fix(ui): menu flicker #normal #of/sc-7 <!-- id:sc-8 -->\n\
             - [ ] feat(ui): the sound #normal <!-- id:sc-9 -->\n\
             \x20 goal: a quiet menu\n\
             - [ ] fix(ui): menu sound #normal #of/sc-9 <!-- id:sc-10 -->\n",
    );
    for kid in ["sc-2", "sc-4", "sc-6", "sc-8", "sc-10"] {
        done(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Id(kid.to_string()),
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap();
    }
    for parent in ["sc-1", "sc-3", "sc-5"] {
        let row = row_of(&v, parent);
        assert!(row.starts_with("- [ ]"), "{parent} closed: {row}");
    }
    for (parent, kid) in [("sc-7", "sc-8"), ("sc-9", "sc-10")] {
        let row = row_of(&v, parent);
        assert!(
            row.starts_with("- [x]") && row.contains(&format!("children: {kid}")),
            "{parent} is no row with work of its own: {row}"
        );
    }
}

// ar-11104: the row of a red stays open when the rows split off it all close, done or dropped,
// and closes when its writer reads the red clear. The retro's row and another writer's caused
// row are no red's, so they close as any parent does.
#[test]
fn a_reds_row_outlives_its_split_rows_and_closes_when_the_red_clears() {
    let v = vault(
        "red-row",
        "",
        "- [ ] check(watch): drift tripped #high <!-- id:sc-1 cause:check.watch:drift origin:fleet-bench -->\n\
             - [ ] fix(ci): match phases by key #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] check(watch): lag tripped #high <!-- id:sc-3 cause:check.watch:lag origin:fleet-bench -->\n\
             - [ ] fix(ci): read the lag once #high #of/sc-3 <!-- id:sc-4 -->\n\
             - [ ] fix(ui): the pause screen #normal <!-- id:sc-5 -->\n\
             - [ ] fix(ui): pause blinks #normal #of/sc-5 <!-- id:sc-6 -->\n\
             - [ ] fix(ui): a gap in the menu #normal <!-- id:sc-7 cause:scout:gap origin:scout -->\n\
             - [ ] fix(ui): menu flicker #normal #of/sc-7 <!-- id:sc-8 -->\n\
             - [ ] fix(kpi): find why it regressed #high <!-- id:sc-9 cause:kpi:cost origin:fleet-bench -->\n\
             - [ ] fix(ci): cache the build #high #of/sc-9 <!-- id:sc-10 -->\n",
    );
    for kid in ["sc-2", "sc-6", "sc-8", "sc-10"] {
        done(
            &v.p,
            &v.log,
            "scratch",
            &Pick::Id(kid.to_string()),
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap();
    }
    cut(&v, "sc-4", Some("not the cause"), None);
    for red in ["sc-1", "sc-3"] {
        let row = row_of(&v, red);
        assert!(
            row.starts_with("- [ ]"),
            "{red} closed on a live red: {row}"
        );
    }
    for (parent, kid) in [("sc-5", "sc-6"), ("sc-7", "sc-8"), ("sc-9", "sc-10")] {
        let row = row_of(&v, parent);
        assert!(
            row.starts_with("- [x]") && row.contains(&format!("children: {kid}")),
            "{parent} is no red's row: {row}"
        );
    }

    let cleared = RetireArgs {
        origin: "fleet-bench".into(),
        keep: vec!["check.watch:lag".into()],
        proof: Some("run:fleet-bench-test".into()),
        within: None,
        dry_run: false,
    };
    let triage = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false);
    retire(&v.p, &v.log, "scratch", Lane::Human, &cleared, &triage).unwrap();
    assert!(row_of(&v, "sc-1").starts_with("- [x]"), "its red cleared");
    assert!(row_of(&v, "sc-3").starts_with("- [ ]"), "its red is live");
}

// From review: an open grandchild under a closed child holds the row open too, a running
// child is its session's to close, and a parent is no surer than its children's proof.
#[test]
fn a_close_reaches_open_grandchildren_and_leaves_a_running_child_to_its_session() {
    let v = vault(
        "grandkids",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [x] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 done:2026-11-20 pr:3 -->\n\
             - [ ] fix(ui): menu flicker on pause #high #of/sc-2 <!-- id:sc-3 -->\n\
             - [/] fix(ui): menu sound #high #of/sc-1 <!-- id:sc-4 run:menu-sound -->\n",
    );
    let one = Pick::Id("sc-1".into());
    let go = |kids: Option<&Children>| {
        drop(
            &v.p,
            &v.log,
            "scratch",
            &one,
            Some("moot"),
            None,
            Lane::Human,
            kids,
        )
    };
    let before = v.read();
    let err = go(None).unwrap_err().to_string();
    assert!(err.contains("sc-3"), "{err}");
    let err = go(Some(&Children::Close)).unwrap_err().to_string();
    assert!(err.contains("sc-4 under sc-1 is running"), "{err}");
    assert_eq!(v.read(), before, "a refusal writes nothing");
}

// ar-9526: a child whose queue item is only queued (`[/]`, no `run:`) is held as a running
// one is: dropping its parent leaves it open for the item to close.
#[test]
fn a_close_leaves_a_child_a_queued_item_holds_to_its_session() {
    let v = vault(
        "queued-kid",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [/] fix(ui): menu sound #high #of/sc-1 <!-- id:sc-2 -->\n",
    );
    let before = v.read();
    let err = drop(
        &v.p,
        &v.log,
        "scratch",
        &Pick::Id("sc-1".into()),
        Some("moot"),
        None,
        Lane::Human,
        Some(&Children::Close),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("sc-2 under sc-1 is started"), "{err}");
    assert_eq!(v.read(), before, "the queued child stays open");
}

#[test]
fn a_parent_of_an_unverified_child_closes_unverified() {
    let v = vault(
        "unverified-kid",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n",
    );
    let two = Pick::Id("sc-2".into());
    done(
        &v.p,
        &v.log,
        "scratch",
        &two,
        None,
        Some("no artifact"),
        None,
        Lane::Human,
        None,
    )
    .unwrap();
    let parent = row_of(&v, "sc-1");
    assert!(parent.starts_with("- [x]"), "{parent}");
    assert!(
        parent.contains("unverified: its children closed, sc-2"),
        "{parent}"
    );
}

// ar-9515: `drop ar-9487 --dup ar-9066` closed its parent ar-9066 "every child was dropped or
// moved" while an item was queued on it. A parent a live item holds is that item's to close, and
// a dup target took the dropped row's work, so neither closes with its last child.
fn stub_queue(v: &Vault, script: &str) {
    let bin = v.root.join("agent-queue");
    crate::exec_stub::write_exec(&bin, script);
    super::super::QUEUE.with(|q| *q.borrow_mut() = bin.to_string_lossy().into_owned());
}

fn cut(v: &Vault, id: &str, why: Option<&str>, dup: Option<&str>) {
    drop(
        &v.p,
        &v.log,
        "scratch",
        &Pick::Id(id.to_string()),
        why,
        dup,
        Lane::Human,
        None,
    )
    .unwrap();
    assert!(row_of(v, id).starts_with("- [x]"));
}

#[test]
fn a_parent_a_queued_item_holds_or_a_drop_folds_into_stays_open() {
    let v = vault(
        "held-parent",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] feat(ui): the pause screen #high <!-- id:sc-3 -->\n\
             - [ ] fix(ui): pause blinks #high #of/sc-3 <!-- id:sc-4 -->\n\
             - [ ] feat(ui): the sound #high <!-- id:sc-5 -->\n\
             - [ ] fix(ui): menu sound #high #of/sc-5 <!-- id:sc-6 -->\n",
    );
    // A stand-in agent-queue: item ui-p1 is queued on sc-1 and on no other row.
    stub_queue(
        &v,
        "#!/bin/sh\n[ \"$1\" = overlaps ] || exit 2; shift\n\
         for a; do [ \"$a\" = sc-1 ] && printf 'sc-1\\tui-p1\\tqueued\\t\\n'; done; exit 0\n",
    );

    cut(&v, "sc-2", Some("moot"), None);
    let held = row_of(&v, "sc-1");
    assert!(held.starts_with("- [ ]"), "a queued item holds it: {held}");

    cut(&v, "sc-4", None, Some("sc-3"));
    let folded = row_of(&v, "sc-3");
    assert!(folded.starts_with("- [ ]"), "it took sc-4's work: {folded}");

    // NEGATIVE CONTROL: a parent no item holds still closes with its last child.
    cut(&v, "sc-6", Some("moot"), None);
    let spent = row_of(&v, "sc-5");
    assert!(
        spent.starts_with("- [x]") && md::is_dropped(&spent),
        "{spent}"
    );
}

// Closing a parent under an item would lose its work, so a queue that cannot answer leaves it open.
#[test]
fn a_parent_stays_open_when_the_queue_cannot_say_who_holds_it() {
    let v = vault(
        "held-parent-err",
        "",
        "- [ ] feat(ui): the credits #high <!-- id:sc-7 -->\n\
             - [ ] fix(ui): credits scroll #high #of/sc-7 <!-- id:sc-8 -->\n",
    );
    stub_queue(&v, "#!/bin/sh\necho 'queue locked' >&2; exit 1\n");
    cut(&v, "sc-8", Some("moot"), None);
    let unknown = row_of(&v, "sc-7");
    assert!(
        unknown.starts_with("- [ ]"),
        "the queue could not say: {unknown}"
    );
}

// ar-10073: a row may sit under another project's row (`#of/` across projects, as ar-10068 under
// home-config's ar-5278), which the parent's own tree never reads, so a drop, `--children drop`,
// a spent close and unfile each left it open under a closed parent. Each now sees it.
fn kid_elsewhere(tag: &str) -> (Vault, std::path::PathBuf) {
    let v = vault(
        tag,
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-1 -->\n\
             - [ ] fix(ui): menu flicker #high #of/sc-1 <!-- id:sc-2 -->\n\
             - [ ] feat(ui): the pause #high <!-- id:sc-4 -->\n\
             - [ ] fix(ui): pause blinks #high #of/sc-4 <!-- id:sc-5 -->\n\
             - [ ] feat(ui): the sound #high <!-- id:sc-6 -->\n",
    );
    let other = v.root.join("projects/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("summary.md"), "# other\n").unwrap();
    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] fix(net): the menu's server half #of/sc-1 <!-- id:ot-1 -->\n\
         - [ ] fix(net): the blink's server half #of/sc-5 <!-- id:ot-2 -->\n\
         - [x] fix(net): the sound's, closed #of/sc-6 <!-- id:ot-3 done:2026-12-01 pr:1 -->\n\
         - [ ] check(epics): verify sc-6 #of/sc-6 <!-- id:ot-4 -->\n",
    )
    .unwrap();
    (v, other)
}

fn drop_moot(v: &Vault, i: &str, kids: Option<&Children>) -> Result<i32> {
    drop(
        &v.p,
        &v.log,
        "scratch",
        &Pick::Id(i.to_string()),
        Some("moot"),
        None,
        Lane::Human,
        kids,
    )
}

#[test]
fn a_child_in_another_project_holds_its_parent_open() {
    let (v, _other) = kid_elsewhere("kid-elsewhere");
    let id = |i: &str| Pick::Id(i.to_string());
    // sc-1's last child here closes, and ot-1 keeps it open.
    let code = done(
        &v.p,
        &v.log,
        "scratch",
        &id("sc-2"),
        Some("pr:7"),
        None,
        None,
        Lane::Human,
        None,
    );
    assert_eq!(code.unwrap(), 0);
    assert!(row_of(&v, "sc-1").starts_with("- [ ]"), "{}", v.read());

    let before = v.read();
    for kids in [
        None,
        Some(Children::Onto("sc-6".into())),
        Some(Children::Close),
    ] {
        let err = drop_moot(&v, "sc-1", kids.as_ref())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("sc-1 has 1 open child row(s) (ot-1 at other human line 5), 1 of them in another project"),
            "{kids:?}: {err}"
        );
    }
    let err = unfile(
        &v.p,
        &v.log,
        "scratch",
        &id("sc-1"),
        "shape it",
        Lane::Human,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("ot-1 at other human line 5"), "{err}");
    // ot-2 sits under sc-5, which `--children drop` would close with sc-4.
    let err = drop_moot(&v, "sc-4", Some(&Children::Close))
        .unwrap_err()
        .to_string();
    assert!(err.contains("ot-2 at other human line 6"), "{err}");
    assert_eq!(v.read(), before, "a refusal writes nothing");
}

// NEGATIVE CONTROLS for the test above.
#[test]
fn a_closed_or_moved_row_elsewhere_holds_nothing_open() {
    let (v, other) = kid_elsewhere("kid-elsewhere-ok");
    let id = |i: &str| Pick::Id(i.to_string());
    // NEGATIVE CONTROLS: a closed row and an epic's verify elsewhere hold nothing open, moving
    // sc-5 leaves ot-2 under an open row, and with ot-1 gone sc-1 drops with sc-2.
    let sc6 = HashSet::from(["sc-6".to_string()]);
    assert!(open_elsewhere(&v.p, "scratch", &sc6).unwrap().is_empty());
    assert_eq!(
        drop_moot(&v, "sc-4", Some(&Children::Onto("sc-6".into()))).unwrap(),
        0
    );
    assert!(row_of(&v, "sc-4").contains("dropped: moot"));
    assert!(row_of(&v, "sc-5").contains("#of/sc-6"));
    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] fix(net): the blink's server half #of/sc-5 <!-- id:ot-2 -->\n",
    )
    .unwrap();
    assert_eq!(drop_moot(&v, "sc-1", Some(&Children::Close)).unwrap(), 0);
    assert!(row_of(&v, "sc-1").contains("dropped: moot"));
    assert!(row_of(&v, "sc-2").contains("dropped: moot"));
    // A move keeps sc-5 open under its id, so ot-2 under it does not refuse the move.
    let writer = Writer::of(None, None, None, None, &[], false);
    let moved = move_to_project(
        &v.p,
        &v.log,
        "scratch",
        "other",
        &id("sc-5"),
        None,
        Lane::Human,
        &writer,
        None,
    );
    assert_eq!(moved.unwrap(), 0, "{}", v.read());
    assert!(fs::read_to_string(other.join("README.md"))
        .unwrap()
        .contains("<!-- id:sc-5"));
}

// ar-10233: the spent close climbed only the closing row's own tree, so a parent whose last open
// child sat in another project stayed open when it closed, and `agent-queue store row-parent-unstart`
// ("it closes with its open children") was false then.
#[test]
fn a_parent_closes_when_its_last_child_in_another_project_closes() {
    let v = vault(
        "spent-elsewhere",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-0 -->\n\
             - [ ] feat(ui): the menu's net half #high #of/sc-0 <!-- id:sc-1 -->\n\
             - [ ] feat(ui): the pause #high <!-- id:sc-4 -->\n\
             - [ ] feat(ui): the sound #high <!-- id:sc-6 -->\n\
             - [ ] fix(ui): sound pops #high #of/sc-6 <!-- id:sc-7 -->\n",
    );
    let other = v.root.join("projects/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("summary.md"), "# other\n").unwrap();
    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] fix(net): the menu's server half #of/sc-1 <!-- id:ot-1 -->\n\
         - [ ] fix(net): the pause's server half #of/sc-4 <!-- id:ot-2 -->\n\
         - [ ] fix(net): the pause's client half #of/sc-4 <!-- id:ot-5 -->\n\
         - [ ] fix(net): the sound's server half #of/sc-6 <!-- id:ot-3 -->\n",
    )
    .unwrap();
    let id = |i: &str| Pick::Id(i.to_string());
    let close = |proj: &str, i: &str| {
        done(
            &v.p,
            &v.log,
            proj,
            &id(i),
            Some("pr:7"),
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap()
    };

    // sc-1's only child is ot-1 in other: closing it closes sc-1, and the climb goes on in
    // scratch to sc-0, whose last child sc-1 was.
    assert_eq!(close("other", "ot-1"), 0);
    for (row, kids) in [("sc-1", "children: ot-1"), ("sc-0", "children: sc-1")] {
        let r = row_of(&v, row);
        assert!(r.starts_with("- [x]") && r.contains(kids), "{}", v.read());
    }

    // NEGATIVE CONTROL: ot-5 in other is still open under sc-4.
    assert_eq!(close("other", "ot-2"), 0);
    assert!(row_of(&v, "sc-4").starts_with("- [ ]"), "{}", v.read());

    // A parent with children in both projects: neither close alone spends it, and its
    // `children:` names both.
    assert_eq!(close("other", "ot-3"), 0);
    assert!(row_of(&v, "sc-6").starts_with("- [ ]"), "sc-7 is open");
    assert_eq!(close("scratch", "sc-7"), 0);
    let sc6 = row_of(&v, "sc-6");
    assert!(sc6.contains("children: sc-7 ot-3"), "{sc6}");
}

// ar-10233: the cross-project climb's other verdicts. A parent whose only children, in another
// project, were all dropped closes as dropped; a child whose parent no project holds closes with
// no climb and no error.
#[test]
fn a_parent_drops_when_its_children_in_another_project_all_drop() {
    let v = vault(
        "dropped-elsewhere",
        "",
        "- [ ] feat(ui): the menu #high <!-- id:sc-0 -->\n",
    );
    let other = v.root.join("projects/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("summary.md"), "# other\n").unwrap();
    fs::write(
        other.join("README.md"),
        "# other\nVersion: v0.1.0\n\n## Tasks\n\
         - [ ] fix(net): the menu's server half #of/sc-0 <!-- id:ot-1 -->\n\
         - [ ] fix(net): the menu's client half #of/sc-0 <!-- id:ot-2 -->\n\
         - [ ] fix(net): a lost half #of/zz-9 <!-- id:ot-3 -->\n",
    )
    .unwrap();
    let go = |i: &str| {
        let pick = Pick::Id(i.to_string());
        drop(
            &v.p,
            &v.log,
            "other",
            &pick,
            Some("not needed"),
            None,
            Lane::Human,
            None,
        )
        .unwrap()
    };
    go("ot-1");
    assert!(row_of(&v, "sc-0").starts_with("- [ ]"), "ot-2 is open");
    go("ot-2");
    let sc0 = row_of(&v, "sc-0");
    assert!(
        sc0.contains("dropped: every child was dropped or moved"),
        "{sc0}"
    );
    go("ot-3");
    let sheet = fs::read_to_string(other.join("README.md")).unwrap();
    assert!(!sheet.contains("a lost half"), "{sheet}");
}
