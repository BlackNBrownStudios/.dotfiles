use super::*;
use crate::intake_review::Inbox;

fn waiting(from: &str, owner: Option<&str>) -> Line {
    Line {
        profile: "home".into(),
        from: from.into(),
        owner: owner.map(str::to_string),
        raw_line: "- fix the queue #high".into(),
        text: Shown::note("fix the queue"),
        source: "human".into(),
        since: Some(0),
        held: None,
        hash: Some("kept-a".into()),
        says: Some(Shown::note("file on dotfiles")),
        off: false,
        writer: None,
        trace: None,
        row: None,
    }
}

#[test]
fn the_waiting_table_has_each_old_column_and_its_view_identity() {
    let l = waiting("outbox", None);
    let t = table(&[&l], None, &BTreeSet::new(), 3600);
    assert_eq!((t.pre, t.id, t.hint), ("i", ID, HINT));
    let cols: Vec<_> = t.cols.iter().map(|c| (c.key, c.name)).collect();
    assert_eq!(
        cols,
        [
            ("title", "line"),
            ("project", "project"),
            ("source", "source"),
            ("since", "age"),
            ("hold", "why held"),
            ("answer", "kept answer"),
        ]
    );
    let values: Vec<_> = t.rows[0].cells.iter().map(|c| c.value.as_str()).collect();
    assert_eq!(
        values,
        [
            "fix the queue",
            "outbox",
            "human",
            "1h00m",
            "",
            "file on dotfiles"
        ]
    );
}

#[test]
fn control_targets_follow_the_shown_rows_and_approval_marks_follow_hashes() {
    let a = waiting("outbox", None);
    let mut b = waiting("lab", Some("human"));
    b.hash = Some("kept-b".into());
    let t = table(&[&b, &a], None, &BTreeSet::from(["kept-a".into()]), 0);
    for (i, row) in t.rows.iter().enumerate() {
        let approve = row.cells[0].ctl.as_ref().unwrap();
        let actions = row.cells[5].ctl.as_ref().unwrap();
        assert_eq!(approve.ctl, "inbox-approve");
        assert!(approve.lead, "the tick box leads its line");
        assert_eq!(actions.ctl, "inbox-actions");
        assert_eq!(approve.target, i.to_string());
        assert_eq!(actions.target, i.to_string());
        assert_eq!(approve.count, Some(i));
    }
}

#[test]
fn a_project_named_outbox_links_to_its_project_and_the_store_does_not() {
    let store = waiting("outbox", None);
    let project = waiting("outbox", Some("human"));
    let t = table(&[&store, &project], None, &BTreeSet::new(), 0);
    let cells: Vec<_> = t.rows.iter().map(|r| &r.cells[1]).collect();
    assert_eq!(cells[0].value, cells[1].value);
    assert!(cells[0].href.is_none());
    assert_eq!(cells[0].tone, Tone::Dim);
    assert_eq!(
        cells[1].href,
        Some(Link::to(Kind::Project, "outbox").href())
    );
}

#[test]
fn unkept_off_and_agent_sheet_lines_say_why_they_cannot_change_answers() {
    let mut bare = waiting("outbox", None);
    bare.hash = None;
    bare.says = None;
    let mut off = waiting("game", Some("human"));
    off.off = true;
    off.held = Some(Shown::note("inbox off"));
    let mut agent = waiting("lab", Some("agent"));
    agent.off = true;
    agent.held = Some(Shown::note("agent sheet"));
    let t = table(&[&bare, &off, &agent], None, &BTreeSet::new(), 0);
    let answers: Vec<_> = t.rows.iter().map(|r| r.cells[5].value.as_str()).collect();
    assert_eq!(
        answers,
        [
            "no kept answer yet: Propose keeps one",
            "inbox off: no sweep reads it",
            "agent sheet: no sweep reads it",
        ]
    );
    let tones: Vec<_> = t.rows.iter().map(|r| r.cells[0].tone).collect();
    assert_eq!(tones, [Tone::Plain, Tone::Dim, Tone::Dim]);
    assert_eq!(t.rows[1].cells[4].value, "inbox off");
    assert_eq!(t.rows[2].cells[4].value, "agent sheet");
    assert!(
        t.rows.iter().all(|r| r.cells[5].ctl.is_some()),
        "Edit and Drop still have controls"
    );
    off.held = None;
    assert_eq!(
        unkept(&off).as_ref().map(Shown::full),
        Some("inbox off: no sweep reads it")
    );
}

#[test]
fn ages_are_unknown_without_a_timestamp_and_never_negative() {
    let mut l = waiting("outbox", None);
    l.since = None;
    assert_eq!(
        table(&[&l], None, &BTreeSet::new(), 100).rows[0].cells[3].value,
        "-"
    );
    l.since = Some(200);
    assert_eq!(
        table(&[&l], None, &BTreeSet::new(), 100).rows[0].cells[3].value,
        "0m"
    );
    l.since = Some(0);
    assert_eq!(
        table(&[&l], None, &BTreeSet::new(), 67 * 3600).rows[0].cells[3].value,
        "2.8d"
    );
    assert_eq!(
        table(&[&l], None, &BTreeSet::new(), 90).rows[0].cells[3].value,
        "2m"
    );
}

#[test]
fn the_lead_keeps_runner_switches_controls_and_partial_read_errors() {
    let r = Review {
        runner_on: Some(false),
        inboxes: [("lab", true), ("game", true), ("site", false)]
            .map(|(p, off)| Inbox {
                profile: "home".into(),
                project: p.into(),
                lines: 1,
                off,
            })
            .into(),
        errors: vec![Shown::note("kept answers unread")],
        ..Review::default()
    };
    let parts = lead(&r);
    let controls: Vec<_> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Ctl(c) => Some((c.ctl, c.target.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(controls, [("inbox-review", ""), ("inbox-switches", "")]);
    let Part::Tiles { tiles } = &parts[0] else {
        panic!("state tiles")
    };
    assert_eq!(
        (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
        ("Triage runner", "off", Tone::Warn)
    );
    assert_eq!(
        tiles[0].href,
        Some(Link::to(Kind::Runner, "inbox-triage").href())
    );
    assert_eq!(
        (tiles[1].label.full(), tiles[1].value.full(), tiles[1].tone),
        ("Inboxes off", "2", Tone::Warn)
    );
    assert_eq!(tiles[1].sub[0].text.full(), "lab, game");
    assert!(parts.iter().any(|p| matches!(p, Part::Tiles { tiles }
        if tiles.iter().any(|t| t.tone == Tone::Bad && t.sub.iter().any(|r| r.text.full() == "not read: kept answers unread")))));
}

#[test]
fn the_section_counts_waiting_kept_and_approved_lines() {
    let mut bare = waiting("lab", Some("human"));
    bare.hash = None;
    let r = Review {
        lines: vec![waiting("outbox", None), bare],
        ..Review::default()
    };
    let s = section(&r, &BTreeSet::from(["kept-a".into()]), 0);
    assert_eq!(s.id, "inbox");
    assert_eq!(
        s.head.unwrap().count.as_deref(),
        Some("2, 1 kept, 1 approved")
    );
    assert!(s
        .parts
        .iter()
        .any(|p| matches!(p, Part::Table(t) if t.rows.len() == 2)));
}

#[test]
fn an_empty_review_has_a_table_that_says_nothing_waits() {
    let s = section(&Review::default(), &BTreeSet::new(), 0);
    let Some(Part::Table(t)) = s.parts.last() else {
        panic!("the table");
    };
    assert!(t.rows.is_empty());
    let says = t.empty.as_ref().map(Shown::full);
    assert_eq!(
        says,
        Some("Nothing waits in the outbox or a project's inbox.")
    );
}

#[test]
fn each_lines_actions_are_carried_by_its_cell_and_only_the_store_moves() {
    let outbox = waiting("outbox", None);
    let project = waiting("outbox", Some("human"));
    let agent = waiting("lab", Some("agent"));
    let t = table(&[&outbox, &project, &agent], None, &BTreeSet::new(), 0);
    for (i, l) in [&outbox, &project, &agent].into_iter().enumerate() {
        let verbs = &t.rows[i].cells[5].ctl.as_ref().unwrap().intake;
        assert_eq!(*verbs, controls(l));
        let keys: Vec<_> = verbs.iter().map(|v| v.key).collect();
        let want = if i == 0 {
            vec!["file", "dup", "skip", "sheet", "move", "edit", "drop"]
        } else {
            vec!["file", "dup", "skip", "sheet", "edit", "drop"]
        };
        assert_eq!(keys, want);
        assert!(verbs.iter().all(|v| v.off.is_none()));
    }
}

#[test]
fn missing_answers_disable_changes_and_off_disables_move_but_not_edit_or_drop() {
    let mut bare = waiting("outbox", None);
    bare.hash = None;
    let bare_verbs = controls(&bare);
    for v in &bare_verbs[..4] {
        assert_eq!(
            v.off.as_ref().map(Shown::full),
            Some("no kept answer yet: Propose keeps one")
        );
    }
    assert!(bare_verbs[4..].iter().all(|v| v.off.is_none()));
    let mut off = waiting("outbox", None);
    off.off = true;
    off.held = Some(Shown::note("inbox off"));
    let off_verbs = controls(&off);
    for v in &off_verbs[..5] {
        assert_eq!(
            v.off.as_ref().map(Shown::full),
            Some("inbox off: no sweep reads it")
        );
    }
    assert!(off_verbs[5..].iter().all(|v| v.off.is_none()));
    let mut agent = waiting("lab", Some("agent"));
    agent.off = true;
    agent.held = Some(Shown::note("agent sheet"));
    let agent_verbs = controls(&agent);
    for v in &agent_verbs[..4] {
        assert_eq!(
            v.off.as_ref().map(Shown::full),
            Some("agent sheet: no sweep reads it")
        );
    }
    assert!(agent_verbs[4..].iter().all(|v| v.off.is_none()));
}
