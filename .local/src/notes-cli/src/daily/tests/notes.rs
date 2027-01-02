use super::*;

#[test]
fn strip_backlog_footer_removes_footer_and_keeps_body() {
    // A note whose last H2 (`## Due`) sits directly above the footer: capture()
    // would grab the `---`/`Backlogs:` lines into Due, so they must be stripped
    // before carry-forward. The section then carries clean, and no stale
    // `Backlogs:` line pre-seeds tomorrow's note.
    let mut c = String::from(
            "# 2026-07-08\n\n## Due\n- [ ] ship it\n\n---\nBacklogs: [[backlogs/fun]] · [[backlogs/carryover]]\n",
        );
    strip_backlog_footer(&mut c);
    assert!(c.ends_with("- [ ] ship it\n"), "body preserved, got: {c:?}");
    assert!(!c.contains("Backlogs:"), "footer stripped");
    // The carried Due section no longer contains the footer lines.
    let due = md::section_lines(&c, "Due").unwrap();
    assert_eq!(due, vec!["- [ ] ship it".to_string()]);
}

#[test]
fn strip_backlog_footer_noop_without_footer() {
    let mut c = String::from("# 2026-07-08\n\n## Due\n- [ ] ship it\n");
    let before = c.clone();
    strip_backlog_footer(&mut c);
    assert_eq!(c, before);
}

#[test]
fn resolve_known_targets() {
    let p = profile("/vault");
    assert_eq!(
        resolve_path(&p, "daily-dir").unwrap(),
        PathBuf::from("/vault/journal/daily")
    );
    assert_eq!(
        resolve_path(&p, "refs").unwrap(),
        PathBuf::from("/vault/journal/refs")
    );
    assert_eq!(resolve_path(&p, "root").unwrap(), PathBuf::from("/vault"));
    assert_eq!(
        resolve_path(&p, "backlog").unwrap(),
        PathBuf::from("/vault/journal/backlog.md")
    );
    // refs-today is under refs; daily note is under daily-dir
    assert!(resolve_path(&p, "refs-today")
        .unwrap()
        .starts_with("/vault/journal/refs"));
    assert!(resolve_path(&p, "daily")
        .unwrap()
        .starts_with("/vault/journal/daily"));
    assert!(resolve_path(&p, "daily").unwrap().extension().is_some()); // .md file
}

#[test]
fn resolve_unknown_is_none() {
    let p = profile("/vault");
    assert!(resolve_path(&p, "bogus").is_none());
}

/// The board is ONE file for every org, so an org whose root is not the vault must still
/// link a path that resolves. The live bug: bnb (root `lab/bnb`) wrote
/// `Board: [[projects/board]]`, i.e. `lab/bnb/projects/board.md`, which was never written --
/// only `lab/projects/board.md` ever existed. An org-relative link cannot name a file
/// outside its own org, so the board is addressed against the vault.
#[test]
fn the_board_link_resolves_from_an_org_that_is_not_the_vault_root() {
    let mut p = profile("/vault");
    p.root = PathBuf::from("/vault/lab/bnb"); // a nested org, like bnb
    p.vault = PathBuf::from("/vault");
    p.board = PathBuf::from("/vault/lab/projects/board.md");

    let link = config::wikilink(&p.vault, &crate::board::board_path(&p).unwrap());
    assert_eq!(link, "lab/projects/board");
    // ...and specifically NOT the org-relative form, which named a file that never existed.
    assert_ne!(link, "projects/board");
}

/// Every org resolves the SAME board. If this can differ per profile, `write()` and the
/// footer can disagree again -- which is exactly how one file came to exist while every
/// other org linked one that did not.
#[test]
fn the_board_is_one_address_for_every_org() {
    let mut a = profile("/vault");
    a.root = PathBuf::from("/vault/lab/bnb");
    let mut b = profile("/vault");
    b.root = PathBuf::from("/vault/employment/jobs/acme");
    assert_eq!(board_path_of(&a), board_path_of(&b));
    fn board_path_of(p: &Profile) -> PathBuf {
        crate::board::board_path(p).unwrap()
    }
}

/// The list an unknown target prints once named `scheduled` and `recurring`, which never resolved.
#[test]
fn every_listed_path_target_resolves() {
    let mut p = profile("/vault");
    p.projects = Some(PathBuf::from("/vault/projects/current"));
    for target in PATH_TARGETS.split(", ") {
        assert!(resolve_path(&p, target).is_some(), "{target}");
    }
}

/// `lab-roots.sh` builds the whole set of org bus roots out of this one target, so it is a
/// cross-repo contract, not an editor convenience. If this target regresses, that file has
/// no other way to find the roots and every org's bus goes quiet.
#[test]
fn resolve_projects_target_is_the_org_bus_root() {
    let mut p = profile("/vault");
    p.projects = Some(PathBuf::from("/vault/projects/current"));
    assert_eq!(
        resolve_path(&p, "projects").unwrap(),
        PathBuf::from("/vault/projects/current")
    );
}

/// An org with no projects root is a real state, and it must read as "no bus here" rather
/// than as an unknown target -- lab_roots skips it, instead of aborting the whole sweep.
#[test]
fn resolve_projects_is_none_when_the_org_has_no_projects_root() {
    let mut p = profile("/vault");
    p.projects = None;
    assert!(resolve_path(&p, "projects").is_none());
    // ...while a sibling target on the same profile still resolves, so this is proving the
    // None comes from `projects` being unset and not from a broken fixture.
    assert!(resolve_path(&p, "root").is_some());
}

#[test]
fn carry_focus_keeps_one_blank_per_group_break() {
    // A swept Focus: lane headings, the sweep's own blank before each, a break in Low.
    let lines = v(&[
        "### Urgent",
        "- [ ] u #urgent",
        "",
        "### Low",
        "- [ ] a #low",
        "",
        "",
        "- [ ] b #low",
        "",
        "---",
        "### Done",
        "- [x] gone",
        "",
    ]);
    let out = carry_focus(&lines, d("2026-06-30"), d("2026-06-29"));
    let shape: Vec<bool> = out.iter().map(|l| l.is_empty()).collect();
    // only the human's break carries: none between lanes, none trailing
    assert_eq!(shape, [false, false, true, false], "{out:?}");
    // a break beside a deferred task never leads, trails or lands in the schedule
    let far = "- [ ] far [2026-07-15]";
    let (keep, defer) = route_by_due(&v(&[far, "", "- [ ] a"]), d("2026-06-30"));
    assert_eq!((keep, defer), (v(&["- [ ] a"]), v(&[far])));
    let (keep, _) = route_by_due(&v(&["- [ ] a", "", far]), d("2026-06-30"));
    assert_eq!(keep, v(&["- [ ] a"]));
    let (keep, _) = route_by_due(&v(&["- [ ] a", far, "", "- [ ] b"]), d("2026-06-30"));
    assert_eq!(keep, v(&["- [ ] a", "", "- [ ] b"]));
}

// A `[/]` row, and a `[/]` child under an open row, stay in progress across the carry: in
// progress lasts until the human flips it.
#[test]
fn carry_focus_keeps_in_progress_rows() {
    let lines = v(&[
        "### Urgent",
        "- [/] trader #c1117 #urgent",
        "    - [/] lot size #c1116",
        "- [ ] garage #c1117 #urgent",
    ]);
    let out = carry_focus(&lines, d("2026-11-18"), d("2026-11-17"));
    assert_eq!(
        out,
        v(&[
            "- [/] trader #c1117 #urgent",
            "    - [/] lot size #c1116",
            "- [ ] garage #c1117 #urgent",
        ])
    );
}

#[test]
fn carry_focus_keeps_the_humans_rules_not_the_sweeps() {
    let lines = v(&[
        "### Low",
        "- [ ] a #low",
        "---",
        "- [ ] b #low",
        "",
        "---",
        "",
        "- [ ] c #low",
        "",
        "---",
        "### Done",
        "- [x] gone",
    ]);
    let out = carry_focus(&lines, d("2026-06-30"), d("2026-06-29"));
    let rules: Vec<bool> = out.iter().map(|l| l == "---").collect();
    // a rule between rows carries (one, even padded by blanks); the one above Done does not
    assert_eq!(rules, [false, true, false, true, false], "{out:?}");
    // and a rule beside a deferred task stays in the note, before the next kept task
    let far = "- [ ] far [2026-07-15]";
    let (keep, defer) = route_by_due(&v(&["- [ ] a", "---", far, "- [ ] b"]), d("2026-06-30"));
    assert_eq!(
        (keep, defer),
        (v(&["- [ ] a", "---", "- [ ] b"]), v(&[far]))
    );
}

#[test]
fn route_by_due_defers_far_future_only() {
    // today 2026-06-30, LEAD_DAYS=2 → horizon 2026-07-02
    let lines = v(&[
        "- [ ] far [2026-07-15]",
        "- [ ] soon [2026-07-01]",
        "- [ ] overdue [2026-06-01]",
        "- [ ] undated",
    ]);
    let (keep, defer) = route_by_due(&lines, d("2026-06-30"));
    assert_eq!(defer, v(&["- [ ] far [2026-07-15]"]));
    assert_eq!(
        keep,
        v(&[
            "- [ ] soon [2026-07-01]",
            "- [ ] overdue [2026-06-01]",
            "- [ ] undated"
        ])
    );
}

// A parked row carries with its follow-up: none given gets one PARK_DAYS out, one not yet come
// keeps its date, and one whose day has come loses #parked so the sweep puts it back in its
// lane. One parked again with a date already past gets a fresh one. A child row tagged #parked
// is its parent's, so it is left alone.
#[test]
fn carry_focus_follows_up_parked_rows() {
    let lines = v(&[
        "### Parked",
        "- [ ] undated #parked #c1201 #high",
        "    - [ ] child #parked #c1201",
        "- [ ] later #parked #c1201 #due1220 #low",
        "- [ ] back today #Parked #c1201 #due1207 #urgent",
        "- [ ] parked again #parked #c1201 #due1203 #normal",
    ]);
    let out = carry_focus(&lines, d("2026-12-07"), d("2026-12-06"));
    assert_eq!(
        out,
        v(&[
            "- [ ] undated #parked #c1201 #due1214 #high",
            "    - [ ] child #parked #c1201",
            "- [ ] later #parked #c1201 #due1220 #low",
            "- [ ] back today #c1201 #due1207 #urgent",
            "- [ ] parked again #parked #c1201 #due1214 #normal",
        ])
    );
}

// A follow-up that fell on a day with no note (a weekend) still brings the row back.
#[test]
fn carry_focus_returns_a_row_whose_follow_up_fell_in_a_gap() {
    let lines = v(&["- [ ] over the weekend #parked #c1201 #due1206 #high"]);
    let out = carry_focus(&lines, d("2026-12-07"), d("2026-12-04"));
    assert_eq!(out, v(&["- [ ] over the weekend #c1201 #due1206 #high"]));
}

// A parked row stays in the note however far off its follow-up is: the schedule would hide it.
#[test]
fn route_by_due_keeps_parked_rows() {
    let parked = "- [ ] waiting on bob #parked #due0115";
    let (keep, defer) = route_by_due(&v(&[parked]), d("2026-12-07"));
    assert!(defer.is_empty(), "{defer:?}");
    assert_eq!(keep, v(&[parked]));
}

#[test]
fn route_by_due_horizon_is_inclusive() {
    // a task due exactly on the horizon stays (surfaces), not deferred
    let (keep, defer) = route_by_due(&v(&["- [ ] edge [2026-07-02]"]), d("2026-06-30"));
    assert!(defer.is_empty());
    assert_eq!(keep, v(&["- [ ] edge [2026-07-02]"]));
}

#[test]
fn promote_schedule_surfaces_due_and_overdue() {
    let content = "\
# Scheduled

## Active
- [ ] far [2026-07-15]
- [ ] soon [2026-07-01]
- [ ] overdue [2026-06-20]
- [ ] undated task

## Done
- [x] finished [2026-01-01]
";
    let (promoted, remaining) = promote_schedule(content, d("2026-06-30"));
    // soon + overdue surface; far + undated stay; Done is never touched
    assert_eq!(promoted.len(), 2);
    // surfaced lines carry the date as the visible due tag, plus a created tag
    assert!(promoted.contains(&"- [ ] soon #c0630 #due0701".to_string()));
    assert!(promoted.contains(&"- [ ] overdue #c0630 #due0620".to_string()));
    // the pen keeps the far-future + undated items and the whole Done section
    assert!(remaining.contains("- [ ] far [2026-07-15]"));
    assert!(remaining.contains("- [ ] undated task"));
    assert!(remaining.contains("- [x] finished [2026-01-01]"));
    // and no longer lists the surfaced ones in Active
    let active = &remaining[..remaining.find("## Done").unwrap()];
    assert!(!active.contains("soon"));
    assert!(!active.contains("overdue"));
}

/// The whole point of the merge: ONE file, ONE pass, and the TOKEN decides whether the
/// master line survives. A `[date]` is consumed; an `(every:…)` is kept. Getting this
/// backwards either loses a one-off silently or resurrects a habit as a duplicate every
/// single morning, and both failures are invisible until the file has rotted.
#[test]
fn a_date_is_consumed_and_a_cadence_is_kept_in_one_pass() {
    let content = "\
# Schedule

## Active
- [ ] timesheets (every:fri)
- [ ] rent (every:1st)
- [ ] standup (every:mon)
- [x] paused habit (every:fri)
- [ ] one-off thing [2026-07-10]
- [ ] far future [2027-01-01]

## Done
- [x] old #d260101
";
    // 2026-07-10 is a Friday, not the 1st, not a Monday.
    let (out, remaining) = promote_schedule(content, d("2026-07-10"));

    let surfaced: Vec<&str> = out.iter().map(|s| s.as_str()).collect();
    assert_eq!(
        surfaced.len(),
        2,
        "friday habit + today's one-off: {surfaced:?}"
    );
    assert!(surfaced.iter().any(|l| l.contains("timesheets")));
    assert!(surfaced.iter().any(|l| l.contains("one-off thing")));
    // cadence stripped, the date kept as the due tag, created-stamped
    assert!(!out
        .iter()
        .any(|l| l.contains("every:") || l.contains("[2026-")));
    assert!(out.iter().all(|l| l.contains("#c0710")));
    assert!(out.contains(&"- [ ] one-off thing #c0710 #due0710".to_string()));

    // the cadence line SURVIVES so it fires again next Friday...
    assert!(remaining.contains("- [ ] timesheets (every:fri)"));
    // ...and the one-off is GONE, so it never fires twice
    assert!(!remaining.contains("one-off thing"));
    // untouched: off-cadence, checked, far-future, and the whole Done section
    assert!(remaining.contains("rent (every:1st)"));
    assert!(remaining.contains("- [x] paused habit"));
    assert!(remaining.contains("far future [2027-01-01]"));
    assert!(remaining.contains("- [x] old #d260101"));
}

/// The footer marker must survive its own labels becoming config-driven, and must not
/// confuse the `---` that `focus_sweep` writes above `### Done` for the footer. Picking
/// that one would truncate the note at Done and delete everything below it — Notes,
/// Work, Watches, Comms and the footer itself — every single morning.
#[test]
fn footer_marker_finds_the_link_footer_not_the_done_rule() {
    let with_done = "# t\n\n## Focus\n- [ ] a\n\n---\n### Done\n- [x] b\n\n## Notes\n\n---\nBacklog: [[journal/backlogs/fun]] · Schedule: [[journal/schedule]]\n";
    let idx = footer_idx(with_done).expect("footer found");
    assert!(
        with_done[idx..].contains("Backlog: [["),
        "picked the wrong rule: {:?}",
        &with_done[idx..idx + 20]
    );
    assert!(
        with_done[..idx].contains("### Done"),
        "Done must survive the truncation"
    );

    // A pre-migration footer still resolves, so an old note migrates in place.
    let legacy = "# t\n\n## Due\n- [ ] x\n\n---\nBacklogs: [[journal/backlogs/fun]]\n";
    assert!(footer_idx(legacy).is_some());

    // A note with no footer yet must report none rather than guessing.
    assert!(footer_idx("# t\n\n## Focus\n- [ ] a\n").is_none());
    // ...including one whose only rule is the Done separator.
    assert!(footer_idx("# t\n\n## Focus\n\n---\n### Done\n- [x] b\n").is_none());
}

/// A line the last sweep never saw is carried as a task with the note under it, and a
/// task dated past the lead window takes its note with it to the schedule.
#[test]
fn a_loose_line_carries_as_a_task_and_a_note_follows_its_task() {
    let dir = std::env::temp_dir().join(format!("notes-loose-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let p = profile(dir.to_str().unwrap());
    std::fs::write(
            dir.join("journal/daily/2026-08-04.md"),
            "# 2026-08-04\n\n## Focus\npasted line\n- bare bullet\n    its note\n\
             - [ ] later [2026-09-01] #high\n    later's note\n- [x] finished\n    gone with it\n\n## Notes\n",
        )
        .unwrap();
    let log = Logger::new(dir.join("log"), false);
    let note = dir.join("journal/daily/2026-08-05.md");
    create_note(&p, &log, d("2026-08-05"), &note).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();

    assert!(out.contains("- [ ] pasted line #c0804 #low\n"), "{out}");
    assert!(
        out.contains("- [ ] bare bullet #c0804 #low\n    its note\n"),
        "{out}"
    );
    assert!(!out.contains("later"), "deferred with its note:\n{out}");
    assert!(!out.contains("gone with it"), "{out}");
    let sched = std::fs::read_to_string(&p.schedule).unwrap();
    assert!(sched.contains("\n    later's note\n"), "{sched}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A dated task surfaces with its note, so the schedule keeps no stray line.
#[test]
fn a_note_leaves_the_schedule_with_its_task() {
    let content =
        "## Active\n- [ ] soon [2026-06-30]\n    its note\n- [ ] far [2026-09-01]\n    stays\n";
    let (promoted, remaining) = promote_schedule(content, d("2026-06-30"));
    assert_eq!(promoted.len(), 2, "{promoted:?}");
    assert_eq!(promoted[1], "    its note");
    assert!(!remaining.contains("its note"), "{remaining}");
    assert!(
        remaining.contains("far [2026-09-01]\n    stays\n"),
        "{remaining}"
    );
}

/// A task already held drops with its note, and two tasks can share a note's words.
#[test]
fn a_note_goes_the_way_of_its_task() {
    let mut seen = std::collections::HashSet::from([md::task_key("- [ ] held")]);
    let lines = [
        "- [ ] held",
        "    see link",
        "- [ ] new",
        "    see link",
        "- [ ] more",
        "    see link",
    ];
    let out = unseen(&lines.map(String::from), &mut seen);
    assert_eq!(out, lines[2..]);
}

/// Runs that start together make one note, and a due row that left the schedule is in it.
#[test]
fn runs_at_once_keep_the_due_rows() {
    let dir = std::env::temp_dir().join(format!("notes-at-once-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = profile(dir.to_str().unwrap());
    std::fs::create_dir_all(&p.daily).unwrap();
    let today = day::today();
    let due = format!("## Active\n- [ ] renew passport [{}]\n", day::text(today));
    std::fs::write(&p.schedule, due).unwrap();
    let note = today_path(&p);
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let log = Logger::new(dir.join("log"), false);
                start.wait();
                ensure_note(&p, &log, today, &note).unwrap();
            });
        }
    });
    let out = std::fs::read_to_string(&note).unwrap();
    assert_eq!(out.matches("renew passport").count(), 1, "{out}");
    let left = std::fs::read_to_string(&p.schedule).unwrap();
    assert!(!left.contains("renew passport"), "{left}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A subtask is its parent's, as a note is: it surfaces, defers and dedups with its row.
#[test]
fn a_subtask_goes_the_way_of_its_parent() {
    let content = "## Active\n- [ ] trip [2026-06-30]\n  - [ ] pack\n- [ ] far [2026-09-01]\n";
    let (promoted, remaining) = promote_schedule(content, d("2026-06-30"));
    assert_eq!(promoted.len(), 2, "{promoted:?}");
    assert_eq!(promoted[1], "  - [ ] pack");
    assert_eq!(remaining, "## Active\n- [ ] far [2026-09-01]\n");

    let far = "- [ ] trip [2026-09-01]";
    let (keep, defer) = route_by_due(
        &v(&["- [ ] a", far, "  - [ ] pack", "- [ ] b"]),
        d("2026-06-30"),
    );
    assert_eq!(keep, v(&["- [ ] a", "- [ ] b"]));
    assert_eq!(defer, v(&[far, "  - [ ] pack"]));

    // Two rows can each have a subtask of the same words, and a row can share a subtask's.
    let held = v(&["- [ ] held", "  - [ ] pack"]);
    let mut seen = row_keys(held.iter().map(String::as_str));
    let rows = v(&[
        "- [ ] x",
        "  - [ ] book",
        "- [ ] y",
        "  - [ ] book",
        "- [ ] pack",
    ]);
    assert_eq!(unseen(&rows, &mut seen), rows);
    // A row already held still brings a subtask the held copy may not have.
    let again = v(&["- [ ] held", "  - [ ] visa"]);
    assert_eq!(unseen(&again, &mut seen), again);
}

/// A subtask that leaves its parent behind becomes a row, so no other row takes it in.
#[test]
fn a_subtask_on_its_own_is_a_row() {
    let content = "## Active\n- [ ] trip\n  - [ ] visa [2026-06-30]\n  - [ ] pack\n";
    let (promoted, remaining) = promote_schedule(content, d("2026-06-30"));
    assert_eq!(promoted.len(), 1, "{promoted:?}");
    assert!(promoted[0].starts_with("- [ ] visa"), "{promoted:?}");
    assert_eq!(remaining, "## Active\n- [ ] trip\n  - [ ] pack\n");

    let lines = v(&[
        "- [ ] a",
        "  - [ ] a1",
        "- [x] b",
        "  - [ ] b1",
        "    - [ ] b2",
    ]);
    let out = carry_focus(&lines, d("2026-06-30"), d("2026-06-29"));
    let starts = ["- [ ] a", "  - [ ] a1", "- [ ] b1", "    - [ ] b2"];
    assert_eq!(out.len(), starts.len(), "{out:?}");
    for (got, want) in out.iter().zip(starts) {
        assert!(got.starts_with(want), "{out:?}");
    }
}

/// A day's Focus opens on the lanes, Parked and Done, nothing above them.
#[test]
fn a_new_note_opens_on_the_lanes() {
    let dir = std::env::temp_dir().join(format!("notes-lanes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = profile(dir.to_str().unwrap());
    let log = Logger::new(dir.join("log"), false);
    std::fs::create_dir_all(&p.daily).unwrap();
    run(&p, &log).unwrap();
    let out = std::fs::read_to_string(today_path(&p)).unwrap();
    assert!(
        out.contains(
            "## Focus\n### Urgent\n\n### High\n\n### Normal\n\n### Low\n\n### Parked\n\n---\n### Done\n"
        ),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Notes is written above Focus, and the footer links the knowledge index.
#[test]
fn new_note_puts_notes_above_focus_and_links_knowledge() {
    let dir = std::env::temp_dir().join(format!("notes-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    let p = profile(dir.to_str().unwrap());
    let log = Logger::new(dir.join("log"), false);
    let note = dir.join("journal/daily/2026-09-30.md");
    create_note(&p, &log, d("2026-09-30"), &note).unwrap();
    ensure_footer(&p, &note).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();

    let notes_at = out.find("## Notes").expect("no Notes");
    let focus_at = out.find("## Focus").expect("no Focus");
    assert!(notes_at < focus_at, "Notes must precede Focus:\n{out}");
    assert!(out.contains("Knowledge: [[journal/index/moc]]"), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `## Morning` sits below Notes and Focus: the briefing headline and its top "Needs you" items
/// as written, the day log's first sentence, then one line for the knowledge logs
/// the previous note did not list. Re-running it changes nothing, and `## Refs` is the one
/// index link that reaches today's partial day log (Morning links yesterday's).
#[test]
fn morning_shows_the_briefing_and_unlisted_knowledge_above_notes() {
    let dir = std::env::temp_dir().join(format!("notes-morning-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
    std::fs::create_dir_all(dir.join("journal/refs/2026-09-30")).unwrap();
    std::fs::create_dir_all(dir.join("knowledge/_log/2026/09")).unwrap();
    std::fs::write(
            dir.join("journal/refs/2026-09-30/briefing.md"),
            "---\ngenerated: true\n---\n\n# Morning briefing\n\nAs of Tue 06:45: 1 thing needs you.\n\n## Needs you\n\n- Unblock: plan awaiting approval (session wave-roll, 9h).\n\n## Quiet\n\n- 15 watches OK\n",
        )
        .unwrap();
    // Today's log is a partial day: it must NOT be the one the note counts.
    std::fs::write(
            dir.join("journal/refs/2026-09-30/shipped.md"),
            "---\ngenerated: true\n---\n\n# Day log, 2026-09-30\n\n1 PR merged in 1 repo. Gathered by `day-log`.\n",
        )
        .unwrap();
    std::fs::create_dir_all(dir.join("journal/refs/2026-09-29")).unwrap();
    std::fs::write(
            dir.join("journal/refs/2026-09-29/shipped.md"),
            "---\ngenerated: true\n---\n\n# Day log, 2026-09-29\n\n3 PRs merged in 2 repos; 4 sessions spent $4.5. Gathered by `day-log`.\n",
        )
        .unwrap();
    for (d, line) in [
        ("28", "- created [[knowledge/a]]: r"),
        ("29", "- updated [[knowledge/b]]: r"),
    ] {
        std::fs::write(
            dir.join(format!("knowledge/_log/2026/09/2026-09-{d}.md")),
            format!("# log\n\n## Changes\n{line}\n"),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("journal/daily/2026-09-29.md"),
        "# 2026-09-29\n\n## Morning\n- Knowledge: [[knowledge/_log/2026/09/2026-09-28]]\n",
    )
    .unwrap();
    let p = profile(dir.to_str().unwrap());
    let log = Logger::new(dir.join("log"), false);
    let note = dir.join("journal/daily/2026-09-30.md");
    create_note(&p, &log, d("2026-09-30"), &note).unwrap();
    refresh_morning(&p, &note, d("2026-09-30")).unwrap();
    let out = std::fs::read_to_string(&note).unwrap();

    let expected = "## Morning\n- Outbox: [[outbox]]\n- Inbox: [[status/inbox]]\n- Briefing: [[journal/refs/2026-09-30/briefing]]\n  - Unblock: plan awaiting approval (session wave-roll, 9h).\n- Shipped: [[journal/refs/2026-09-29/shipped]] 3 PRs merged in 2 repos; 4 sessions spent $4.5\n- Knowledge: 0 new, 1 updated (2026-09-29) [[knowledge/_log/2026/09/2026-09-29]]\n";
    assert!(out.contains(expected), "{out}");
    assert!(
            out.contains("# 2026-09-30\n\nBriefing: As of Tue 06:45: 1 thing needs you. [[journal/refs/2026-09-30/briefing]]\n\n## Notes"),
            "headline under the title, above Notes:\n{out}"
        );
    let at = |h: &str| out.find(h).unwrap_or_else(|| panic!("no {h}:\n{out}"));
    assert!(
        at("## Notes") < at("## Focus") && at("## Focus") < at("## Morning"),
        "{out}"
    );
    assert!(
        !out.contains("2026-09-28"),
        "already listed yesterday:\n{out}"
    );

    refresh_morning(&p, &note, d("2026-09-30")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&note).unwrap(),
        out,
        "a second pass must not write"
    );
    link_refs_on(&p, &log, d("2026-09-30")).unwrap();
    let after = std::fs::read_to_string(&note).unwrap();
    assert!(
        after.contains("## Refs") && after.contains("2026-09-30/_index"),
        "today's partial log is reached through the refs index:\n{after}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// One byte that is not UTF-8 in the schedule or the backlog stops the new note: read as empty,
/// the file would be saved over with only the day's defers, or a returned task would land twice.
#[test]
fn a_bad_byte_in_the_schedule_or_backlog_stops_the_note_and_leaves_the_file() {
    let dir = std::env::temp_dir().join(format!("notes-bad-byte-{}", std::process::id()));
    for which in ["schedule", "backlog"] {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("journal/daily")).unwrap();
        let p = profile(dir.to_str().unwrap());
        std::fs::write(
            dir.join("journal/daily/2026-08-04.md"),
            "# 2026-08-04\n\n## Focus\n- [ ] later [2026-09-01] #high\n\n## Notes\n",
        )
        .unwrap();
        let file = if which == "schedule" {
            &p.schedule
        } else {
            &p.backlog
        };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let bad = b"## Active\n- [ ] kept [2026-12-01]\n- [ ] caf\xe9\n".to_vec();
        std::fs::write(file, &bad).unwrap();
        let log = Logger::new(dir.join("log"), false);
        let note = dir.join("journal/daily/2026-08-05.md");
        let err = create_note(&p, &log, d("2026-08-05"), &note).unwrap_err();
        assert!(format!("{err:#}").contains(which), "{which}: {err:#}");
        assert_eq!(std::fs::read(file).unwrap(), bad, "{which} is as it was");
        assert!(
            !note.exists(),
            "{which}: no note on a file that does not read"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
