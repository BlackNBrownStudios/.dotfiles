use super::verbs::{drop, dropped, edit, restore, show};
use super::*;

use crate::md::date as d;

fn at(s: &str) -> ZonedDateTime {
    crate::moment::parse(s).unwrap()
}

fn vault(name: &str) -> (PathBuf, Profile, Logger) {
    let dir = std::env::temp_dir().join(format!("notes-report-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let mut p = crate::config::test_profile(dir.to_str().unwrap());
    p.state_dir = dir.join("state");
    let log = Logger::new(dir.join("log"), false);
    (dir, p, log)
}

fn new(title: &str, summary: &str, day: &str) -> New {
    New {
        title: title.into(),
        summary: summary.into(),
        body: "Detail line.\n".into(),
        day: d(day),
        slug: None,
        needs_you: false,
        from: "item-1".into(),
    }
}

/// Add writes the contract, list reads it back, read marks it, and a second add of the same
/// slug is a revision: same file, created kept, updated moved, read cleared.
#[test]
fn add_list_read_and_a_same_slug_revision() {
    let (dir, p, log) = vault("cycle");
    let mut n = new(
        "Nightly flake readout",
        "  4 flaky specs\n2 quarantined",
        "2026-11-24",
    );
    n.body = "# Old heading\n\nThe table.\n".into();
    let (path, id) = add(&p, &log, &n, &at("2026-11-24T07:02:00-08:00")).unwrap();
    assert_eq!(id, "2026-11-24-nightly-flake-readout");
    assert_eq!(path, dir.join("inbox/2026-11-24/nightly-flake-readout.md"));
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("---\nkind: report\nid: 2026-11-24-nightly-flake-readout\ntitle: \"Nightly flake readout\"\nsummary: |-\n  4 flaky specs\n  2 quarantined\nfrom: \"item-1\"\nneeds_you: false\ncreated: 2026-11-24T07:02:00-08:00\nupdated: 2026-11-24T07:02:00-08:00\nread: \"\"\n---\n\n# Nightly flake readout\n\nThe table.\n"), "{text}");

    let rows = list(&p, None, false, false);
    assert_eq!(rows.len(), 1);
    let j = rows[0].json(&p, d("2026-11-24"));
    assert_eq!(j["summary"], "4 flaky specs\n2 quarantined");
    assert_eq!(j["read"], Value::Null);
    assert_eq!(j["stream"], true);
    assert_eq!(j["target"], "inbox/2026-11-24/nightly-flake-readout");
    assert_eq!(list(&p, None, true, false).len(), 1);

    read(&p, &log, &id, &at("2026-11-24T09:00:00-08:00")).unwrap();
    let rows = list(&p, None, false, false);
    assert_eq!(rows[0].read, "2026-11-24T09:00:00-08:00");
    assert!(list(&p, None, true, false).is_empty());

    n.summary = "5 flaky specs".into();
    add(&p, &log, &n, &at("2026-11-24T10:00:00-08:00")).unwrap();
    let rows = list(&p, None, false, false);
    assert_eq!(rows.len(), 1, "a revision, not a duplicate");
    assert_eq!(rows[0].created, "2026-11-24T07:02:00-08:00");
    assert_eq!(rows[0].updated, "2026-11-24T10:00:00-08:00");
    assert_eq!(rows[0].read, "", "a revision is unread again");
    assert_eq!(rows[0].summary, "5 flaky specs");

    // The stored report passed back as the body, with a section appended: one frontmatter,
    // one title, the old body kept.
    n.body = format!(
        "{}\n## Morning\n\nAll green.\n",
        fs::read_to_string(&path).unwrap()
    );
    add(&p, &log, &n, &at("2026-11-24T11:00:00-08:00")).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("kind: report").count(), 1, "{text}");
    assert!(
        text.ends_with(
            "\n---\n\n# Nightly flake readout\n\nThe table.\n\n## Morning\n\nAll green.\n"
        ),
        "{text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The inbox page's Reports: the stream only, an unread needs-you report first, an older
/// day's report dated, a read one from an older day gone (the archive), and a digest never.
#[test]
fn inbox_lines_are_the_stream_needs_you_first() {
    let (dir, p, log) = vault("inbox");
    let today = d("2026-11-24");
    add(
        &p,
        &log,
        &new("Fresh audit", "All clear.", "2026-11-24"),
        &at("2026-11-24T09:00:00-08:00"),
    )
    .unwrap();
    let mut urgent = new(
        "Sign the BAA",
        "One form waits.\nSecond line.",
        "2026-11-23",
    );
    urgent.needs_you = true;
    add(&p, &log, &urgent, &at("2026-11-23T08:00:00-08:00")).unwrap();
    let (_, old_id) = add(
        &p,
        &log,
        &new("Old read", "Done.", "2026-11-22"),
        &at("2026-11-22T08:00:00-08:00"),
    )
    .unwrap();
    read(&p, &log, &old_id, &at("2026-11-23T08:00:00-08:00")).unwrap();
    add(
        &p,
        &log,
        &new("Too old", "Stale.", "2026-11-10"),
        &at("2026-11-10T08:00:00-08:00"),
    )
    .unwrap();
    fs::create_dir_all(dir.join("journal/refs/2026-11-24")).unwrap();
    fs::write(
        dir.join("journal/refs/2026-11-24/briefing.md"),
        "---\ngenerated: true\n---\n# Briefing\n",
    )
    .unwrap();
    assert_eq!(
        inbox_lines(&p, today),
        [
            "[[inbox/2026-11-23/sign-the-baa|Sign the BAA]] (needs you) (11-23): One form waits.",
            "[[inbox/2026-11-24/fresh-audit|Fresh audit]]: All clear.",
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Negative controls: no summary, a summary over 5 lines, non-ASCII text, and a slug that
/// names a file that is not a report are each refused, and nothing is written.
#[test]
fn add_refuses_what_breaks_the_contract() {
    let (dir, p, log) = vault("refuse");
    let now = &at("2026-11-24T07:00:00-08:00");
    let err = |n: &New| add(&p, &log, n, now).unwrap_err().to_string();
    assert!(err(&new("T", "  \n", "2026-11-24")).contains("needs a --summary"));
    assert!(err(&new("T", "1\n2\n3\n4\n5\n6", "2026-11-24")).contains("at most 5"));
    assert!(err(&new("Load fell \u{2014} a lot", "s", "2026-11-24")).contains("non-ASCII"));
    assert!(err(&new("", "s", "2026-11-24")).contains("--title"));
    let mut fm = new("T", "s", "2026-11-24");
    fm.body = "---\ntags: [x]\n---\nbody\n".into();
    assert!(err(&fm).contains("frontmatter of its own"));
    fs::create_dir_all(dir.join("inbox/2026-11-24")).unwrap();
    fs::write(dir.join("inbox/2026-11-24/my-paste.md"), "pasted\n").unwrap();
    assert!(err(&new("My paste", "s", "2026-11-24")).contains("is not a report"));
    assert_eq!(
        fs::read_to_string(dir.join("inbox/2026-11-24/my-paste.md")).unwrap(),
        "pasted\n"
    );
    assert!(list(&p, None, false, false).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

/// The refs index lists Digests and Your notes from the files themselves, and no report:
/// a file with no frontmatter is a capture, `list` skips it without --all, a report left in
/// refs is neither indexed nor listed, and filing a report writes no index anywhere.
#[test]
fn the_refs_index_lists_digests_and_notes_and_a_paste_is_a_capture() {
    let (dir, p, log) = vault("index");
    let refs = dir.join("journal/refs/2026-11-24");
    fs::create_dir_all(&refs).unwrap();
    fs::write(
        refs.join("briefing.md"),
        "---\ngenerated: true\n---\n\n# Briefing\n",
    )
    .unwrap();
    fs::write(
        refs.join("agnostic-ci.md"),
        "nd: a pasted transcript tail\n",
    )
    .unwrap();
    fs::write(
        refs.join("stray.md"),
        "---\nkind: report\ntitle: \"Stray\"\n---\n# Stray\n",
    )
    .unwrap();
    fs::write(
        refs.join("_index.md"),
        "---\nid: \"2026-11-24-refs\"\n---\n# Refs\n",
    )
    .unwrap();
    let mut ups = new(
        "UPS switch: did it work?",
        "Load fell 76% -> 41%\nreplug needed",
        "2026-11-24",
    );
    ups.needs_you = true;
    add(&p, &log, &ups, &at("2026-11-24T15:40:00-08:00")).unwrap();
    add(
        &p,
        &log,
        &new("Board cleanup", "212 -> 168 rows", "2026-11-24"),
        &at("2026-11-24T11:15:00-08:00"),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(refs.join("_index.md")).unwrap(),
        "---\nid: \"2026-11-24-refs\"\n---\n# Refs\n",
        "filing a report leaves the refs index alone"
    );
    assert!(!dir.join("inbox/2026-11-24/_index.md").exists());

    rebuild_index(&p, d("2026-11-24")).unwrap();
    let index = fs::read_to_string(refs.join("_index.md")).unwrap();
    let want = "## Digests\n\n- [[journal/refs/2026-11-24/briefing|Briefing]]\n\n## Your notes\n\n- [[journal/refs/2026-11-24/agnostic-ci|agnostic-ci]]\n";
    assert!(index.starts_with("---\ngenerated: true\n"), "{index}");
    assert!(index.ends_with(want), "{index}");
    assert!(
        !index.contains("Stray") && !index.contains("UPS"),
        "{index}"
    );

    let reports = list(&p, None, false, false);
    assert_eq!(
        reports.iter().map(|e| e.stem.as_str()).collect::<Vec<_>>(),
        ["ups-switch-did-it-work", "board-cleanup"]
    );
    let every = list(&p, None, false, true);
    let kind = |s: &str| every.iter().find(|e| e.stem == s).unwrap().kind;
    assert_eq!(kind("agnostic-ci"), Kind::Capture);
    assert_eq!(kind("briefing"), Kind::Digest);
    assert_eq!(kind("board-cleanup"), Kind::Report);
    assert!(every.iter().all(|e| e.stem != INDEX && e.stem != "stray"));
    let _ = fs::remove_dir_all(&dir);
}

/// An archived inbox day is found by list, read and add; an archived refs day by list --all,
/// the refs index and the link resolver; and a refs link to a moved report resolves to the
/// inbox, live or archived.
#[test]
fn an_archived_day_resolves() {
    let (dir, p, log) = vault("archive");
    let old = dir.join("inbox/archive/2026-10/2026-10-03");
    fs::create_dir_all(&old).unwrap();
    assert_eq!(inbox_day_dir(&p, d("2026-10-03")), old);
    add(
        &p,
        &log,
        &new("Old audit", "it was fine", "2026-10-03"),
        &at("2026-10-03T08:00:00-07:00"),
    )
    .unwrap();
    assert!(
        old.join("old-audit.md").is_file(),
        "a write to an archived day stays there"
    );
    assert!(!dir.join("inbox/2026-10-03").exists());

    let rows = list(&p, Some(d("2026-10-01")), false, false);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].target(&p),
        "inbox/archive/2026-10/2026-10-03/old-audit"
    );
    assert!(
        !rows[0].stream(d("2026-11-24")),
        "an old unread report is in the archive"
    );
    assert!(list(&p, Some(d("2026-11-01")), false, false).is_empty());
    read(
        &p,
        &log,
        "2026-10-03-old-audit",
        &at("2026-11-24T08:00:00-08:00"),
    )
    .unwrap();
    assert!(list(&p, None, true, false).is_empty());
    // A split day (a live folder made after the archive) is read from both folders.
    let live = dir.join("inbox/2026-10-03");
    fs::create_dir_all(&live).unwrap();
    let split: Vec<_> = days_in(&p.inbox(), 1)
        .into_iter()
        .filter(|(day, _)| *day == d("2026-10-03"))
        .collect();
    assert_eq!(
        split,
        vec![
            (d("2026-10-03"), live.clone()),
            (d("2026-10-03"), old.clone())
        ],
        "both halves are read"
    );
    assert!(
        find(&p, "2026-10-03-old-audit").is_ok(),
        "read finds the archived half"
    );
    fs::remove_dir_all(&live).unwrap();

    let refs_old = dir.join("journal/refs/archive/2026/2026-10/2026-10-03");
    fs::create_dir_all(&refs_old).unwrap();
    fs::write(refs_old.join("notes.md"), "a capture\n").unwrap();
    assert_eq!(refs_day_dir(&p, d("2026-10-03")), refs_old);
    assert_eq!(
        index_target(&p, d("2026-10-03")),
        "journal/refs/archive/2026/2026-10/2026-10-03/_index"
    );
    assert_eq!(
        list(&p, None, false, true).len(),
        2,
        "the report and the capture"
    );

    assert_eq!(
        moved_targets(&p, "journal/refs/2026-10-03/notes"),
        [
            "journal/refs/archive/2026/2026-10/2026-10-03/notes",
            "inbox/2026-10-03/notes",
            "inbox/archive/2026-10/2026-10-03/notes",
        ]
    );
    assert!(moved_targets(&p, "outbox").is_empty());
    assert!(moved_targets(&p, "journal/refs/notadate/x").is_empty());
    let _ = fs::remove_dir_all(&dir);
}

/// The nightly archive: an inbox day before today moves under `archive/YYYY-MM/`, today's
/// stays, a refs day over a week old moves under `refs/archive/YYYY/YYYY-MM/` and a recent
/// one stays, a second run moves nothing, and a day that already has an archive folder
/// merges into it without overwriting.
#[test]
fn archive_past_moves_old_days_and_is_idempotent() {
    let (dir, p, log) = vault("nightly");
    let now = &at("2026-11-26T01:00:00-08:00");
    let today = d("2026-11-26");
    for day in ["2026-11-24", "2026-11-25", "2026-11-26"] {
        add(&p, &log, &new(day, "s", day), now).unwrap();
    }
    for day in ["2026-11-10", "2026-11-19", "2026-11-26"] {
        let refs = dir.join("journal/refs").join(day);
        fs::create_dir_all(&refs).unwrap();
        fs::write(refs.join("briefing.md"), "---\ngenerated: true\n---\n").unwrap();
    }
    let dry = archive_past(&p, &log, today, true).unwrap();
    assert_eq!(dry, Moved { inbox: 2, refs: 1 });
    assert!(
        dir.join("inbox/2026-11-24").is_dir(),
        "a dry run moves nothing"
    );

    let moved = archive_past(&p, &log, today, false).unwrap();
    assert_eq!(moved, Moved { inbox: 2, refs: 1 });
    assert!(dir
        .join("inbox/archive/2026-11/2026-11-24/2026-11-24.md")
        .is_file());
    assert!(dir.join("inbox/archive/2026-11/2026-11-25").is_dir());
    assert!(dir.join("inbox/2026-11-26").is_dir());
    assert!(!dir.join("inbox/2026-11-24").exists());
    assert!(dir
        .join("journal/refs/archive/2026/2026-11/2026-11-10/briefing.md")
        .is_file());
    assert!(dir.join("journal/refs/2026-11-19").is_dir());
    assert_eq!(
        archive_past(&p, &log, today, false).unwrap(),
        Moved::default()
    );
    assert_eq!(
        list(&p, None, false, false).len(),
        3,
        "the archive is still read"
    );

    // A day that already has an archive folder merges: a new file moves, an identical one
    // goes, a different one stays where it is.
    let live = dir.join("inbox/2026-11-24");
    fs::create_dir_all(&live).unwrap();
    let arch = dir.join("inbox/archive/2026-11/2026-11-24");
    fs::write(
        live.join("2026-11-24.md"),
        fs::read(arch.join("2026-11-24.md")).unwrap(),
    )
    .unwrap();
    fs::write(live.join("late.md"), "late\n").unwrap();
    fs::write(arch.join("clash.md"), "one\n").unwrap();
    fs::write(live.join("clash.md"), "two\n").unwrap();
    archive_past(&p, &log, today, false).unwrap();
    assert!(arch.join("late.md").is_file());
    assert!(!live.join("2026-11-24.md").exists());
    assert_eq!(fs::read_to_string(live.join("clash.md")).unwrap(), "two\n");
    assert_eq!(fs::read_to_string(arch.join("clash.md")).unwrap(), "one\n");
    let _ = fs::remove_dir_all(&dir);
}

/// The one-time move of reports out of refs: live and archived refs days both land in the
/// inbox (then past days archive), digests and captures stay, a day left with only its index
/// loses the folder, a day with a digest gets its index rebuilt without the report, an
/// identical twin is dropped, a different twin is a conflict left in place, and a second run
/// does nothing.
#[test]
fn migrate_moves_reports_out_of_refs_once() {
    let (dir, p, log) = vault("migrate");
    let today = d("2026-11-26");
    let report = |title: &str| {
        format!("---\nkind: report\ntitle: \"{title}\"\nread: \"\"\n---\n\n# {title}\n")
    };
    let live = dir.join("journal/refs/2026-11-25");
    let old = dir.join("journal/refs/archive/2026/2026-10/2026-10-03");
    let only = dir.join("journal/refs/2026-11-24");
    for d in [&live, &old, &only] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(live.join("a.md"), report("A")).unwrap();
    fs::write(live.join("briefing.md"), "---\ngenerated: true\n---\n# B\n").unwrap();
    fs::write(live.join("paste.md"), "pasted\n").unwrap();
    fs::write(live.join("_index.md"), "stale index listing A\n").unwrap();
    fs::write(old.join("b.md"), report("B")).unwrap();
    fs::write(only.join("c.md"), report("C")).unwrap();
    fs::write(only.join("_index.md"), "stale\n").unwrap();
    fs::create_dir_all(dir.join("inbox/2026-11-25")).unwrap();
    fs::write(dir.join("inbox/2026-11-25/a.md"), report("A")).unwrap();

    let m = migrate(&p, &log, today).unwrap();
    assert_eq!(
        (m.moved, m.duplicates, m.conflicts.len()),
        (2, 1, 0),
        "{m:?}"
    );
    assert_eq!(m.archived, Moved { inbox: 3, refs: 0 });
    for f in [
        "inbox/archive/2026-11/2026-11-25/a.md",
        "inbox/archive/2026-11/2026-11-24/c.md",
        "inbox/archive/2026-10/2026-10-03/b.md",
    ] {
        assert!(dir.join(f).is_file(), "{f}");
    }
    assert!(live.join("paste.md").is_file() && live.join("briefing.md").is_file());
    assert!(!live.join("a.md").exists());
    let index = fs::read_to_string(live.join("_index.md")).unwrap();
    assert!(
        index.contains("[[journal/refs/2026-11-25/briefing|B]]"),
        "{index}"
    );
    assert!(!index.contains("listing A"), "{index}");
    assert!(!only.exists(), "a day left with only its index goes");
    assert_eq!(list(&p, None, false, false).len(), 3);
    assert_eq!(list(&p, None, false, true).len(), 5);

    // A second run does nothing.
    let again = migrate(&p, &log, today).unwrap();
    assert_eq!(
        (again.moved, again.duplicates, again.conflicts.len()),
        (0, 0, 0)
    );
    assert_eq!(again.archived, Moved::default());

    // A twin that differs stays in refs and is named.
    fs::write(live.join("a.md"), report("A, revised")).unwrap();
    let clash = migrate(&p, &log, today).unwrap();
    assert_eq!(clash.conflicts, vec![live.join("a.md")]);
    assert!(live.join("a.md").is_file());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn slugs_and_ids() {
    assert_eq!(
        slugify("UPS switch: did moving the CI boxes cut the load?"),
        "ups-switch-did-moving-the-ci-boxes-cut-the-load"
    );
    assert_eq!(slugify("  --  "), "");
    assert!(valid_slug("night-shift"));
    assert!(
        !valid_slug("Night-shift")
            && !valid_slug("a--b")
            && !valid_slug("-a")
            && !valid_slug("../x")
    );
    let (dir, p, _) = vault("ids");
    assert!(find(&p, "2026-11-24").is_err());
    assert!(find(&p, "2026-11-24-../../x").is_err());
    assert!(find(&p, "2026-11-24-missing")
        .unwrap_err()
        .to_string()
        .contains("no report"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn frontmatter_reads_quoted_values_and_blocks() {
    let fm = frontmatter(
        "---\ntitle: \"a \\\"q\\\" b\"\nsummary: |-\n  one\n  two\nread: \"\"\nplain: x\n---\nbody",
    )
    .unwrap();
    assert_eq!(fm["title"], "a \"q\" b");
    assert_eq!(fm["summary"], "one\ntwo");
    assert_eq!(fm["read"], "");
    assert_eq!(fm["plain"], "x");
    assert_eq!(body("---\na: b\n---\n\n# T\n"), "\n# T\n");
    assert_eq!(body("# T\n"), "# T\n");
    // An empty block, and a `---` rule in the body, end where the first `---` line does.
    assert!(frontmatter("---\n---\n# T\n").unwrap().is_empty());
    assert_eq!(frontmatter("---\na: b\n---\nx\n---\n").unwrap().len(), 1);
    assert!(frontmatter("# T\n").is_none());
}

/// Two reports a day apart: (dir, profile, log, path of the first, its id, the second's id).
fn two_reports(name: &str) -> (PathBuf, Profile, Logger, PathBuf, String, String) {
    let (dir, p, log) = vault(name);
    let (path, id) = add(
        &p,
        &log,
        &new("Disk report", "disk at 80%", "2026-12-19"),
        &at("2026-12-19T07:00:00-08:00"),
    )
    .unwrap();
    let (_, other) = add(
        &p,
        &log,
        &new("CI report", "all green", "2026-12-20"),
        &at("2026-12-20T07:00:00-08:00"),
    )
    .unwrap();
    (dir, p, log, path, id, other)
}

fn drop_at(p: &Profile, log: &Logger, id: &str, why: &str, by: &str, when: &str) -> Result<Entry> {
    drop(p, log, id, why, by, &at(when))
}

/// Edit rewrites the summary and keeps the body; show prints the file.
#[test]
fn edit_rewrites_the_summary_and_show_prints_it() {
    let (dir, p, log, _, id, _) = two_reports("edit");
    let e = edit(
        &p,
        &log,
        &id,
        "disk at 85%\nprune soon",
        &at("2026-12-19T08:00:00-08:00"),
    )
    .unwrap();
    assert_eq!(e.summary, "disk at 85%\nprune soon");
    let text = show(&p, &id).unwrap();
    assert!(
        text.contains("summary: |-\n  disk at 85%\n  prune soon\n"),
        "{text}"
    );
    assert!(
        text.contains("updated: 2026-12-19T08:00:00-08:00\n"),
        "{text}"
    );
    assert!(
        text.ends_with("# Disk report\n\nDetail line.\n"),
        "the body is kept: {text}"
    );
    assert!(edit(&p, &log, &id, "", &at("2026-12-19T08:00:00-08:00")).is_err());
    let _ = fs::remove_dir_all(dir);
}

/// Drop takes a report off `list` and the inbox page with a stamp; show still finds it, and a
/// second drop is refused.
#[test]
fn drop_takes_a_report_off_list_and_the_page() {
    let (dir, p, log, path, id, other) = two_reports("drop");
    let day = "2026-12-20T09:00:00-08:00";
    assert!(
        drop_at(&p, &log, &id, " ", "human", day).is_err(),
        "a drop needs a why"
    );
    drop_at(&p, &log, &id, "stale", "human", day).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\ndropped: \"stale 2026-12-20 by human\"\n"),
        "{text}"
    );
    let ids: Vec<String> = list(&p, None, false, false).iter().map(Entry::id).collect();
    assert_eq!(
        ids,
        std::slice::from_ref(&other),
        "a dropped report leaves the list"
    );
    assert!(inbox_lines(&p, d("2026-12-20"))
        .iter()
        .all(|l| !l.contains("Disk report")));
    assert!(show(&p, &id).is_ok(), "show still finds a dropped report");
    assert!(drop_at(&p, &log, &id, "again", "human", day).is_err());
    let _ = fs::remove_dir_all(dir);
}

/// `dropped` lists newest drop first, a same-slug revision keeps the drop, and restore puts it
/// back.
#[test]
fn dropped_lists_newest_first_and_restore_puts_it_back() {
    let (dir, p, log, path, id, other) = two_reports("restore");
    drop_at(&p, &log, &id, "stale", "human", "2026-12-20T09:00:00-08:00").unwrap();
    drop_at(
        &p,
        &log,
        &other,
        "done",
        "ar-1",
        "2026-12-21T09:00:00-08:00",
    )
    .unwrap();
    let rows: Vec<String> = dropped(&p).iter().map(Entry::dropped_tsv).collect();
    assert_eq!(
        rows,
        [
            format!("2026-12-21\tar-1\tdone\t{other}\tCI report"),
            format!("2026-12-20\thuman\tstale\t{id}\tDisk report"),
        ]
    );
    assert_eq!(dropped(&p)[0].dropped_json()["by"], "ar-1");

    // A same-slug revision is new content, but the human's drop stands.
    let revision = new("Disk report", "disk at 90%", "2026-12-19");
    add(&p, &log, &revision, &at("2026-12-20T10:00:00-08:00")).unwrap();
    assert_eq!(dropped(&p).len(), 2);

    restore(&p, &log, &id).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("dropped:"));
    let ids: Vec<String> = list(&p, None, false, false).iter().map(Entry::id).collect();
    assert_eq!(ids, std::slice::from_ref(&id));
    // NEGATIVE CONTROL: a report not dropped is not restored.
    assert!(restore(&p, &log, &id).is_err());
    let _ = fs::remove_dir_all(dir);
}
