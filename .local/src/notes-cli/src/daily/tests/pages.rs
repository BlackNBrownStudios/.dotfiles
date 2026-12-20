use super::*;

/// A note created before the briefing lands picks it up on the briefing's `link-refs`, not
/// only on the next `notes today`.
#[test]
fn link_refs_renders_a_briefing_written_after_the_note() {
    let dir = std::env::temp_dir().join(format!("notes-linkrefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    std::fs::create_dir_all(dir.join("journal/refs/2026-09-30")).unwrap();
    let p = profile(dir.to_str().unwrap());
    let log = Logger::new(dir.join("log"), false);
    let note = dir.join("journal/daily/2026-09-30.md");
    create_note(&p, &log, d("2026-09-30"), &note).unwrap();
    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    assert!(std::fs::read_to_string(&note)
        .unwrap()
        .contains("- Briefing: not written yet"));

    std::fs::write(
        dir.join("journal/refs/2026-09-30/briefing.md"),
        "# Morning briefing\n\nAs of Tue 06:45, 0 page(s).\n",
    )
    .unwrap();
    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();
    assert!(
        out.contains(
            "\nBriefing: As of Tue 06:45, 0 page(s). [[journal/refs/2026-09-30/briefing]]\n"
        ),
        "{out}"
    );
    assert!(!out.contains("Briefing: not written yet"), "{out}");
    assert!(
        !out.contains("## Refs"),
        "the briefing is not listed twice:\n{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `## Refs` is one link to the day's index: the per-file lines an older `link-refs` wrote
/// go, a line the human typed stays, and a ref written after the last run is listed by the
/// index with no new line in the note.
#[test]
fn refs_is_one_index_link_and_a_late_ref_lands_in_the_index() {
    let dir = std::env::temp_dir().join(format!("notes-refsindex-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let refs = dir.join("journal/refs/2026-09-30");
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    std::fs::create_dir_all(&refs).unwrap();
    let p = profile(dir.to_str().unwrap());
    let log = Logger::new(dir.join("log"), false);
    let note = dir.join("journal/daily/2026-09-30.md");
    create_note(&p, &log, d("2026-09-30"), &note).unwrap();
    let mut text = std::fs::read_to_string(&note).unwrap();
    text = insert_before_footer(
            &text,
            "\n## Refs\n- [[journal/refs/2026-09-30/old-paste]]\n- [[journal/refs/2026-09-30/old-paste|my paste]]\n- my own line\n",
        );
    std::fs::write(&note, text).unwrap();
    std::fs::write(refs.join("old-paste.md"), "pasted\n").unwrap();

    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();
    assert!(
            out.contains("## Refs\n- [[journal/refs/2026-09-30/_index]]\n- [[journal/refs/2026-09-30/old-paste|my paste]]\n- my own line\n"),
            "{out}"
        );
    assert!(!out.contains("old-paste]]"), "{out}");

    std::fs::write(refs.join("late.md"), "written after the run\n").unwrap();
    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&note).unwrap(),
        out,
        "the note is unchanged"
    );
    let index = std::fs::read_to_string(refs.join("_index.md")).unwrap();
    assert!(
        index.contains("- [[journal/refs/2026-09-30/late|late]]"),
        "{index}"
    );

    // A day left with nothing to list loses the index link; the human's lines stay.
    std::fs::remove_file(refs.join("late.md")).unwrap();
    std::fs::remove_file(refs.join("old-paste.md")).unwrap();
    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();
    assert!(
        out.contains("## Refs\n- [[journal/refs/2026-09-30/old-paste|my paste]]\n- my own line\n"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A note rendered when Morning sat at the top gets it moved under Focus, above Projects.
#[test]
fn morning_moves_under_focus_and_above_projects() {
    let dir = std::env::temp_dir().join(format!("notes-morning-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let p = profile(dir.to_str().unwrap());
    let note = dir.join("journal/daily/2026-09-30.md");
    std::fs::write(
            &note,
            "# 2026-09-30\n\n## Morning\n- Briefing: old\n\n## Notes\n\n## Focus\n- [ ] a\n\n---\n### Done\n\n## Projects\n- [[x]]\n",
        )
        .unwrap();
    refresh_morning(&p, &note, d("2026-09-30")).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();
    assert_eq!(
            out,
            "# 2026-09-30\n\n## Notes\n\n## Focus\n- [ ] a\n\n---\n### Done\n\n## Morning\n- Outbox: [[outbox]]\n- Inbox: [[status/inbox]]\n- Briefing: not written yet\n- Shipped: not written yet\n- Knowledge: nothing compiled yet\n\n## Projects\n- [[x]]\n"
        );
    let _ = std::fs::remove_dir_all(&dir);
}

/// No briefing yet and no logs ever: the section says so instead of disappearing.
#[test]
fn morning_says_what_is_missing() {
    let dir = std::env::temp_dir().join(format!("notes-morning-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let p = profile(dir.to_str().unwrap());
    assert_eq!(
            morning_section(&p, None, d("2026-09-30")),
            "## Morning\n- Outbox: [[outbox]]\n- Inbox: [[status/inbox]]\n- Briefing: not written yet\n- Shipped: not written yet\n- Knowledge: nothing compiled yet\n"
        );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Five Needs you items: Morning copies the top `morning_items()` (3) as written and counts the rest
/// on the briefing line, so the block stays inside its eight lines (comms-lint morning, ar-3865).
/// Control: three items fit, so none is counted.
#[test]
fn morning_copies_the_top_items_and_counts_the_rest() {
    let dir = std::env::temp_dir().join(format!("notes-morning-cap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/refs/2026-09-30")).unwrap();
    let p = profile(dir.to_str().unwrap());
    let briefing = |n: usize| {
        let items: String = (1..=n).map(|k| format!("- Answer ask {k}.\n")).collect();
        std::fs::write(
            dir.join("journal/refs/2026-09-30/briefing.md"),
            format!(
                "# Briefing\n\nAs of Tue 06:45.\n\n## Needs you\n\n{items}\n## Quiet\n\n- ok\n"
            ),
        )
        .unwrap();
        morning_section(&p, None, d("2026-09-30"))
    };
    let out = briefing(5);
    assert!(
        out.contains("- Briefing: [[journal/refs/2026-09-30/briefing]], 2 more there\n  - Answer ask 1.\n  - Answer ask 2.\n  - Answer ask 3.\n- Shipped:"),
        "{out}"
    );
    assert_eq!(
        morning_items(),
        3,
        "8 lines in channels.toml less the 5 fixed ones"
    );
    assert_eq!(out.lines().skip(1).count(), 8, "{out}");
    let out = briefing(3);
    assert!(
        out.contains("- Briefing: [[journal/refs/2026-09-30/briefing]]\n  - Answer ask 1.\n"),
        "{out}"
    );
    assert!(
        out.contains("  - Answer ask 3.\n") && !out.contains("more there"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Control: yesterday's log is missing but today's partial one exists. The line says "not
/// written yet" and never falls back to today's count.
#[test]
fn morning_shipped_never_falls_back_to_today() {
    let dir = std::env::temp_dir().join(format!("notes-morning-ship-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/refs/2026-09-30")).unwrap();
    std::fs::write(
        dir.join("journal/refs/2026-09-30/shipped.md"),
        "# Day log\n\n71 PRs merged in 3 repos.\n",
    )
    .unwrap();
    let p = profile(dir.to_str().unwrap());
    let out = morning_section(&p, None, d("2026-09-30"));
    assert!(out.contains("- Shipped: not written yet\n"), "{out}");
    assert!(!out.contains("71 PRs"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The headline line lands under the title, is replaced (not stacked) when the briefing
/// changes, and a title-less note is left alone.
#[test]
fn title_line_is_set_replaced_and_removed() {
    let note = "---\ndate: x\n---\n\n# 2026-09-30\n\n## Notes\n";
    let a = set_title_line(note, Some("Briefing: one [[b]]"));
    assert_eq!(
        a,
        "---\ndate: x\n---\n\n# 2026-09-30\n\nBriefing: one [[b]]\n\n## Notes\n"
    );
    let b = set_title_line(&a, Some("Briefing: two [[b]]"));
    assert_eq!(b, a.replace("one", "two"));
    assert_eq!(set_title_line(&b, None), note);
    let commented = "---\n# not a title\n---\n\n# 2026-09-30\n";
    assert_eq!(
        set_title_line(commented, Some("Briefing: x")),
        "---\n# not a title\n---\n\n# 2026-09-30\n\nBriefing: x\n\n"
    );
    assert_eq!(
        set_title_line("no title\n", Some("Briefing: x")),
        "no title\n"
    );
}

/// A note whose `## Refs` was joined onto the previous section gets its blank line back, once.
#[test]
fn headings_get_a_blank_line_above_them() {
    let dir = std::env::temp_dir().join(format!("notes-space-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let note = dir.join("n.md");
    std::fs::write(
        &note,
        "# d\n\n## Projects\n- [[x]]\n## Refs\n- [[r]]\n```\n## not a heading\n```\n",
    )
    .unwrap();
    space_headings(&note).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();
    assert_eq!(
        out,
        "# d\n\n## Projects\n- [[x]]\n\n## Refs\n- [[r]]\n```\n## not a heading\n```\n"
    );
    space_headings(&note).unwrap();
    assert_eq!(std::fs::read_to_string(&note).unwrap(), out);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A section added above the footer is separated from what comes before it by a blank line.
#[test]
fn a_block_inserted_before_the_footer_gets_a_blank_line() {
    let note = "# d\n\n## Projects\n- [[x]]\n\n---\n- Backlog: [[b]]\n";
    let out = insert_before_footer(note, "\n## Refs\n- [[r]]\n");
    assert!(out.contains("- [[x]]\n\n## Refs\n- [[r]]\n"), "{out}");
}

/// With Focus as the last H2, repeated `notes today` passes (footer, then sweep) must
/// leave the note byte-identical with exactly one footer, last. The live bug: the sweep
/// ate the footer into Focus and every run appended another.
#[test]
fn footer_and_sweep_are_stable_when_focus_is_last() {
    let dir = std::env::temp_dir().join(format!("notes-footer-sweep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let p = profile(dir.to_str().unwrap());
    let note = dir.join("journal/daily/2026-10-02.md");
    std::fs::write(
        &note,
        "# 2026-10-02\n\n## Notes\n\n## Focus\n- [ ] a #high\n- [x] b\n",
    )
    .unwrap();
    let pass = || {
        ensure_footer(&p, &note).unwrap();
        let c = std::fs::read_to_string(&note).unwrap();
        if let Some(s) = crate::sweep::sweep_section(&c, |h| h.eq_ignore_ascii_case("Focus")) {
            std::fs::write(&note, s).unwrap();
        }
        std::fs::read_to_string(&note).unwrap()
    };
    let first = pass();
    let second = pass();
    assert_eq!(first, second, "a second run rewrote the note");
    assert_eq!(first.matches("Schedule:").count(), 1, "{first}");
    let footer = &first[footer_idx(&first).expect("footer lost its rule")..];
    assert!(
        footer
            .trim()
            .lines()
            .skip(1)
            .all(|l| l.starts_with("- ") && l.contains("[[")),
        "footer is not last, or not one link per line:\n{first}"
    );
    assert!(
        first.contains("### Done\n- [x] b"),
        "sweep did not run:\n{first}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A line carrying BOTH tokens is a contradiction the format allows. It must land in
/// exactly one branch or it surfaces twice; the date wins as the more specific
/// instruction, and the line is consumed.
#[test]
fn a_line_with_both_triggers_fires_once_and_is_consumed() {
    let content = "# S\n\n## Active\n- [ ] weird [2026-07-10] (every:fri)\n\n## Done\n";
    let (out, remaining) = promote_schedule(content, d("2026-07-10"));
    assert_eq!(out.len(), 1, "must not surface twice: {out:?}");
    assert!(!remaining.contains("weird"), "date wins, so it is consumed");
}

#[test]
fn remove_section_strips_named_block() {
    let c = "# t\n\n## Focus\n- a\n\n## Watches\n- OK x\n\n---\nBacklogs: [[fun]]\n";
    let out = remove_section(c, "Watches");
    assert!(!out.contains("## Watches"));
    assert!(out.contains("## Focus"));
    assert!(out.contains("- a"));
    assert!(out.contains("Backlogs: [[fun]]"));
    // absent heading → unchanged
    assert_eq!(remove_section(c, "Nope"), c);
}

/// The premise of the whole change: nothing generated may move the daily note's footer.
///
/// The footer used to carry `Inbox ({pending})`, so it was rewritten every time a capture
/// landed AND it appeared and vanished as the count crossed zero - in the one line the
/// status pages depend on holding still. Without this test the feature can ship looking
/// correct and still rewrite the note every time mail arrives.
#[test]
fn the_footer_carries_no_counts_and_survives_a_changed_inbox() {
    let dir = std::env::temp_dir().join(format!("notes-footer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let daily = dir.join("journal/daily");
    let inbox = dir.join("inbox");
    std::fs::create_dir_all(&daily).unwrap();
    std::fs::create_dir_all(&inbox).unwrap();

    let p = profile(dir.to_str().unwrap());
    let today = Local::now().date_naive();
    let note = daily.join(format!("{}.md", today.format("%Y-%m-%d")));
    let log = Logger::new(dir.join("log"), false);
    create_note(&p, &log, today, &note).unwrap();
    ensure_footer(&p, &note).unwrap();
    let before = std::fs::read_to_string(&note).unwrap();

    // A capture arrives: exactly what used to move the footer.
    std::fs::write(
        inbox.join(format!("{}.md", today.format("%Y-%m-%d"))),
        "- a captured thing\n- another\n",
    )
    .unwrap();
    ensure_footer(&p, &note).unwrap();
    let after = std::fs::read_to_string(&note).unwrap();

    assert_eq!(before, after, "a new capture must not touch the note");

    let footer = after.rsplit("\n---\n").next().unwrap();
    assert!(
        !footer.chars().any(|c| c.is_ascii_digit()),
        "the footer must carry no counts:\n{footer}"
    );
    for feed in ["- Watches: [[status/watches]]", "- Comms: [[status/comms]]"] {
        assert!(
            footer.contains(feed),
            "the footer must reach {feed}:\n{footer}"
        );
    }
    // The intake links lead `## Morning` instead, so each has one home.
    for moved in ["[[status/inbox]]", "[[outbox]]"] {
        assert!(!footer.contains(moved), "{moved} is in Morning:\n{footer}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn watch_rows_rank_sort_and_bucket() {
    let dir = std::env::temp_dir().join(format!("notes-watch-{}", std::process::id()));
    let wdir = dir.join("watches");
    let sdir = dir.join("state");
    std::fs::create_dir_all(&wdir).unwrap();
    std::fs::create_dir_all(&sdir).unwrap();
    std::fs::write(
        wdir.join("api.yaml"),
        "name: api\ndescription: prod api\nprobe: http\ninterval: 5m\n",
    )
    .unwrap();
    std::fs::write(
        wdir.join("router.yaml"),
        "name: router\ndescription: 5ghz dfs\nprobe: command\ninterval: 15m\n",
    )
    .unwrap();
    std::fs::write(
        wdir.join("parked.yaml.paused"),
        "name: parked\ndescription: on hold\nprobe: metric\ninterval: 5m\n",
    )
    .unwrap();
    std::fs::write(sdir.join("api.state"), "OK\n").unwrap();
    std::fs::write(sdir.join("router.state"), "TRIP\n").unwrap();

    let mut p = profile(dir.to_str().unwrap());
    p.watches = Some(wdir.clone());
    p.watches_state = sdir.clone();

    let rows = watch_rows(&p);
    // Every watch survives now, healthy ones included -- the page has a `## Quiet` to put
    // them in, where the note's one-glance section could only afford the exceptions.
    assert_eq!(rows.len(), 3);
    assert_eq!(
        watch_summary(&rows),
        "3 watches - 1 OK, 1 tripped, 1 paused"
    );
    assert_eq!(rows[0].name, "router"); // unhealthy first
    assert_eq!(rows[1].name, "api"); // healthy next
    assert_eq!(rows[2].name, "parked"); // paused last

    // A paused watch needs you too: it is silently not watching. Same rule the note's
    // section used (`rank != 1`), so the page inherits it rather than reinventing it.
    let page = watches_page(&p);
    let attention: Vec<&str> = page
        .rows
        .iter()
        .filter(|r| r.attention)
        .map(|r| r.head.as_str())
        .collect();
    assert_eq!(
        attention,
        vec!["TRIP router (command, 15m)", "paused parked (metric, 5m)"]
    );

    // watches unset is the opt-in gate: no rows, and no stat line to render.
    p.watches = None;
    assert!(watch_rows(&p).is_empty());
    assert!(watches_page(&p).stat.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_yaml_block_marker_never_reaches_the_page() {
    // The regression this pins: every fixture above uses a plain one-line
    // `description:`, and real manifests overwhelmingly do not — a long description
    // is exactly when you reach for `>-`. So the daily note rendered
    // `- TRIP deploy-drift - >- (command, 6h)` for most watches, printing the YAML
    // marker as if it were the text, and no test noticed because none used a block.
    let dir = std::env::temp_dir().join(format!("notes-watch-blk-{}", std::process::id()));
    let wdir = dir.join("watches");
    let sdir = dir.join("state");
    std::fs::create_dir_all(&wdir).unwrap();
    std::fs::create_dir_all(&sdir).unwrap();

    // A current manifest: one-line `what` + `where`, with the essay in `description`.
    std::fs::write(
            wdir.join("drift.yaml"),
            "name: drift\n\
             what: >-\n  dotfiles-drift reports nothing: no repo behind main, no mirror adrift.\n\
             why: >-\n  A merged file goes live only when stow has run.\n\
             where: >-\n  ~/.dotfiles and the private overlay\n\
             description: >-\n  Trip when what is MERGED stops being what is RUNNING.\n\n  A second paragraph that must not leak into the line.\n\
             probe: command\ninterval: 6h\n",
        )
        .unwrap();
    // A legacy manifest: block `description`, no legibility fields at all.
    std::fs::write(
        wdir.join("legacy.yaml"),
        "name: legacy\ndescription: |-\n  first line\n  second line\nprobe: http\ninterval: 5m\n",
    )
    .unwrap();
    std::fs::write(sdir.join("drift.state"), "TRIP\n").unwrap();
    std::fs::write(sdir.join("legacy.state"), "OK\n").unwrap();

    let mut p = profile(dir.to_str().unwrap());
    p.watches = Some(wdir.clone());
    p.watches_state = sdir.clone();

    let out = status::render(&p.root, &p.daily, &watches_page(&p));

    // The marker must never reach the page. This is the assertion that fails on the old
    // parser, and the only one that really matters.
    assert!(
        !out.contains(">-") && !out.contains("|-"),
        "a YAML block marker leaked into the page:\n{out}"
    );

    assert!(out.contains("_2 watches - 1 OK, 1 tripped"), "{out}");
    // `where` becomes the `at:` sub-bullet -- for a `probe: command` watch it is the only
    // thing naming the system, since a command watch carries no `target`.
    assert!(
        out.contains("- TRIP drift (command, 6h)")
            && out.contains("  - at: ~/.dotfiles and the private overlay"),
        "{out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn promote_schedule_noop_when_all_far() {
    let content = "## Active\n- [ ] later [2027-01-01]\n\n## Done\n";
    let (promoted, remaining) = promote_schedule(content, d("2026-06-30"));
    assert!(promoted.is_empty());
    assert_eq!(remaining, content);
}

#[test]
fn sheet_actions_list_what_sessions_did_to_your_sheets_and_count_the_rest() {
    use crate::ingest::Event;
    let row = |action, lane, line: &str| {
        let mut e = Event::row(action, "demo", "", lane, line);
        e.ts = "2026-11-05T10:41:00-08:00".into();
        e.by = "human".into();
        e
    };
    let mut events = vec![
        Event::row("added", "outbox", "", "", "- [ ] a drop"),
        row("added", "", "- [ ] filed later"),
        Event::new("filed", "demo", "demo", "filed later"),
        row("added", "", "- [ ] stays put"),
        Event::new("sweep", "outbox", "outbox", "inbox sweep"),
    ];
    for n in 1..=5 {
        let line = format!("- [ ] a row <!-- id:dm-{n} -->");
        events.push(row("edited", "agent", &line));
    }
    // A session closing a row on the human's sheet is the one kind listed.
    let mut closed = row("done", "human", "- [ ] shipped <!-- id:dm-9 -->");
    closed.by = "5227cc0a".into();
    events.push(closed);
    let lines = sheet_actions(&events);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("10:41 done ") && lines[0].contains("dm-9"),
        "{}",
        lines[0]
    );
    assert!(lines[0].ends_with(": shipped"), "{}", lines[0]);
    // The human's own add and the five agent-lane edits are one count.
    assert_eq!(lines[1], "6 other writes: `notes log`");

    let many: Vec<_> = (0..SHEET_ACTIONS_SHOWN + 2)
        .map(|n| {
            let mut e = row("done", "human", &format!("- [ ] row {n}"));
            e.by = "5227cc0a".into();
            e
        })
        .collect();
    let lines = sheet_actions(&many);
    assert_eq!(lines.len(), SHEET_ACTIONS_SHOWN + 1);
    assert_eq!(lines[0], "+2 older, not shown: `notes log`");
    assert!(lines[1].ends_with("row 2"), "{}", lines[1]);
}

#[test]
fn the_inbox_page_lists_open_decisions_of_both_owners_highest_first_and_counts_the_rest() {
    let root = std::env::temp_dir().join(format!("inbox-decide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    let demo = root.join("demo");
    std::fs::create_dir_all(&demo).unwrap();
    std::fs::write(
        demo.join("README.md"),
        "## Tasks\n\
             - [ ] decide(squad): followers that fight with you #low #size/m <!-- id:dm-1 -->\n\
             - [x] decide(old): a settled one <!-- id:dm-2 -->\n\
             - [ ] feat(ui): not a decision <!-- id:dm-3 -->\n\
             - [ ] decide(server): run a home server or not #urgent <!-- id:dm-4 -->\n\
             - [ ] decide(lanes): which lane a game takes #owner/agent <!-- id:dm-9 -->\n",
    )
    .unwrap();
    let bare = |n: &str| n.to_string();
    let dirs = vec![("demo".to_string(), demo.clone())];
    assert_eq!(
        decisions(&dirs, &bare),
        vec![
            "dm-4 demo: run a home server or not (urgent, 0d)",
            "dm-9 demo (agent): which lane a game takes (normal, 0d)",
            "dm-1 demo: followers that fight with you (low, 0d)",
        ]
    );
    // Past the cap the rest are counted per project, most first.
    let big = root.join("big");
    std::fs::create_dir_all(&big).unwrap();
    let rows: String = (1..=12)
        .map(|i| format!("- [ ] decide(x): question {i} <!-- id:bg-{i} -->\n"))
        .collect();
    std::fs::write(big.join("README.md"), format!("## Tasks\n{rows}")).unwrap();
    let both = vec![dirs[0].clone(), ("big".to_string(), big)];
    let lines = decisions(&both, &bare);
    assert_eq!(lines.len(), DECISIONS_SHOWN + 1);
    assert_eq!(lines[0], "dm-4 demo: run a home server or not (urgent, 0d)");
    assert_eq!(lines[DECISIONS_SHOWN], "... and 5 more: big 3, demo 2");
    // On the page: its own section after Needs you, the answer form first.
    let out = status::render(&p.root, &p.daily, &inbox_page_in(&p, &dirs, None));
    let at = |h: &str| out.find(h).unwrap_or_else(|| panic!("{h} missing:\n{out}"));
    assert!(at("## Needs you") < at("## Decisions for you"));
    assert!(at("## Decisions for you") < at("## Handled today"));
    assert!(out.contains(
        "## Decisions for you\nAnswer in the outbox: `<id>: <your answer>`\n\n- dm-4 [["
    ));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_inbox_page_shows_where_each_line_went_and_what_waits() {
    use crate::ingest::{record, Event};
    let root = std::env::temp_dir().join(format!("inbox-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    record(
        &p,
        &Event::new("moved", "outbox", "demo", "loading screens"),
    );
    let mut filed = Event::new("filed", "demo", "demo", "loading screens");
    filed.lane = "human".into();
    filed.id = Some("dm-4".into());
    filed.row = Some("feat(ui): loading screens".into());
    record(&p, &filed);
    let demo = root.join("demo");
    std::fs::create_dir_all(demo.join("agent")).unwrap();
    std::fs::write(demo.join("agent").join("README.md"), "## Tasks\n").unwrap();
    std::fs::write(
            demo.join("README.md"),
            "## Inbox\n- [ ] still in the inbox\n\n## Tasks\n- [ ] feat(ui): loading screens #size/s <!-- id:dm-4 filed:2026-11-05 -->\n",
        )
        .unwrap();
    let mut dup = Event::new("dup", "nc", "nc", "focus and outbox");
    dup.id = Some("nc-9".into());
    record(&p, &dup);
    let mut left = Event::new("left", "outbox", "", "a thought");
    left.why = Some("not a task".into());
    record(&p, &left);
    // A second sweep leaves the same line again: one row, the latest why.
    left.why = Some("still not a task".into());
    record(&p, &left);
    // A line left that is no longer in the outbox is intake's own: counted, never listed.
    record(&p, &Event::new("left", "outbox", "", "gone since"));
    // An ask is listed once however many sweeps made it, and its outbox line not again.
    let mut ask = Event::new("asked", "outbox", "", "pick a colour");
    ask.why = Some("ask-12".into());
    record(&p, &ask);
    record(&p, &ask);
    let mut refused = Event::new("refused", "demo", "", "do the thing #medium");
    refused.why = Some("retired priority #medium".into());
    record(&p, &refused);
    // A refused outbox line still waits there, with intake's reason.
    let mut refused_outbox = Event::new("refused", "outbox", "", "bad #medium");
    refused_outbox.why = Some("retired priority #medium".into());
    record(&p, &refused_outbox);
    let mut plan = Event::new("planned", "demo", "", "feat(ui): a brand kit #size/l");
    plan.id = Some("dm-5".into());
    plan.why = Some("3 plan lines, split into 2 rows".into());
    record(&p, &plan);
    // A verb's own write is not intake: it is counted under the sheets section, never a red row.
    let mut removed = Event::row("removed", "focus", "", "", "- [ ] a Focus row");
    removed.by = "human".into();
    record(&p, &removed);
    for id in ["dm-1", "dm-2"] {
        let line = format!("- [ ] a row <!-- id:{id} -->");
        record(&p, &Event::row("edited", "demo", "", "agent", &line));
    }
    // A session's new row on the human sheet is intake; the human's own add is not.
    let line = "- [ ] decide(squad): followers and a squad that join and fight with you #size/m <!-- id:dm-6 -->";
    let mut session_add = Event::row("added", "demo", "", "human", line);
    session_add.by = "5227cc0a".into();
    record(&p, &session_add);
    let mut own_add = Event::row("added", "demo", "", "human", "- [ ] mine <!-- id:dm-8 -->");
    own_add.by = "human".into();
    record(&p, &own_add);
    let mut agent_filed = Event::new("filed", "outbox", "demo", "a follow-up");
    agent_filed.lane = "agent".into();
    agent_filed.id = Some("dm-7".into());
    agent_filed.row = Some("test(x): a follow-up".into());
    record(&p, &agent_filed);
    // The queue, dispatch and land steps share the record and stay off the page.
    for (stage, action) in [
        ("queue", "item-moved"),
        ("dispatch", "started"),
        ("land", "merged"),
    ] {
        let mut chain = Event::new(action, "demo", "running", "a queued task");
        chain.stage = Some(stage.into());
        record(&p, &chain);
    }
    record(
        &p,
        &Event::new("moved", "focus", "demo", "still in the inbox"),
    );
    std::fs::write(
            &p.outbox,
            "# Outbox\n\n## Outbox\n- [ ] new one\n- [ ] a thought\n- [ ] a thought\n- [ ] pick a colour\n- [ ] bad #medium\n",
        )
        .unwrap();
    let page = inbox_page_in(
        &p,
        &[("demo".into(), demo)],
        Some("87% untouched (7d, 7 of 8 right, 1 pending, triage-untouched)"),
    );
    let out = status::render(&p.root, &p.daily, &page);
    // An event row leads with its HH:MM, the test's clock: mask it.
    let masked = crate::ingest::on_day(&p, &dup.ts[..10])
        .iter()
        .fold(out.clone(), |o, e| {
            o.replace(&format!("- {} ", &e.ts[11..16]), "- HH:MM ")
        });
    let body = masked
        .split_once("## Needs you\n")
        .and_then(|(_, b)| b.split_once("\n---\n"))
        .map(|(b, _)| b)
        .unwrap();
    assert_eq!(
            body,
            "\
- HH:MM asked you (outbox): pick a colour
  - answer: agent-ask card ask-12
- waiting in the outbox: new one
- in the outbox, not filed: a thought
  - why: still not a task
- in the outbox, refused: bad #medium
  - why: retired priority #medium

## Handled today
- 2 filed, 1 joined, 1 planned, 1 added by sessions, 1 moved to a project inbox, 2 left, 2 refused; each line and where it went: `notes log`
- dropped today: 0; list: `notes outbox dropped`, `notes ptask <project> inbox dropped`, `notes inbox dropped`

## Waiting in project inboxes
- [[demo/README|demo]]: 1 waiting

## Your sheets, changed by sessions
- 4 other writes: `notes log`
"
        );
    assert!(page.stat.unwrap().ends_with(
            ": 2 filed, 1 joined, 1 planned, 1 added by sessions, 2 left, 1 asked you, 2 refused, 5 waiting (4 in the outbox), 0 captured; triage score 87% untouched (7d, 7 of 8 right, 1 pending, triage-untouched)"
        ));
    assert!(
        out.contains("\nfiled: made a new row - joined:"),
        "the guide line:\n{out}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dropped_today_reads_synced_stores_and_ignores_old_and_restored_lines() {
    let root = std::env::temp_dir().join(format!("inbox-dropped-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    fs::create_dir_all(&p.captures).unwrap();
    let today = d("2026-12-20");
    let gone = "## Dropped\n- gone <!-- at:0 dropped: stale 2026-12-20 by another-host -->\n- old <!-- at:0 dropped: stale 2026-12-19 by human -->\n- undated\n";
    fs::create_dir_all(p.outbox.parent().unwrap()).unwrap();
    fs::write(&p.outbox, format!("## Outbox\n- restored\n\n{gone}")).unwrap();
    fs::write(p.captures.join("2026-12-19.md"), gone).unwrap();
    let sheet = root.join("demo.md");
    fs::write(
        &sheet,
        format!("## Tasks\n- [x] board row <!-- dropped: stale 2026-12-20 by human -->\n\n{gone}"),
    )
    .unwrap();
    let sheets = std::collections::HashMap::from([("demo".into(), sheet.clone())]);
    assert_eq!(dropped_today(&p, &sheets, today).unwrap(), 3);
    fs::write(&sheet, "## Inbox\n- restored\n").unwrap();
    assert_eq!(dropped_today(&p, &sheets, today).unwrap(), 2);
    fs::write(&sheet, [0xff]).unwrap();
    assert!(dropped_today(&p, &sheets, today).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_triage_score_is_judge_evals_cell_for_the_pages_profile_or_none() {
    let root = std::env::temp_dir().join(format!("inbox-score-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let p = crate::config::test_profile(&root.to_string_lossy());
    let stub = |name: &str, body: &str| {
        let f = root.join(name);
        crate::exec_stub::write_exec(&f, &format!("#!/usr/bin/env bash\n{body}\n"));
        f.to_string_lossy().into_owned()
    };
    let limit = std::time::Duration::from_secs(20);
    let cell = stub(
        "cell",
        r#"[ "$*" = "inbox-triage --json" ] || exit 2
printf '{"agents":[{"agent":"ask-judge","score_7d":{"text":"x","title":"y"}},{"agent":"inbox-triage","score_7d":{"text":"n<30","title":"7d, 3 of 4 right, %s"}}]}' "$NOTES_PROFILE""#,
    );
    assert_eq!(
        triage_score(&p, &cell, limit).as_deref(),
        Some(format!("n<30 (7d, 3 of 4 right, {})", p.name).as_str())
    );
    let other_lane = stub(
        "other",
        r#"echo '{"agents":[{"agent":"ask-judge","score_7d":{"text":"x","title":"y"}}]}'"#,
    );
    assert_eq!(triage_score(&p, &other_lane, limit), None);
    assert_eq!(
        triage_score(&p, &stub("fails", "echo '{}'; exit 1"), limit),
        None
    );
    assert_eq!(
        triage_score(&p, &root.join("none").to_string_lossy(), limit),
        None
    );
    // A judge-eval that never answers is killed at the guard, not waited on.
    let stuck = stub("stuck", "exec tail -f /dev/null");
    let start = std::time::Instant::now();
    assert_eq!(
        triage_score(&p, &stuck, std::time::Duration::from_millis(300)),
        None
    );
    assert!(start.elapsed() < limit, "waited {:?}", start.elapsed());
    let _ = std::fs::remove_dir_all(&root);
}
