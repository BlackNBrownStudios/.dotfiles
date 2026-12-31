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
