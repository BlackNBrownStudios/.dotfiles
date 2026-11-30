use super::*;

// A sheet mid-roadmap: one open task in the open version, two aimed later, and a section
// that must survive everything.
const SHEET: &str = "\
# demo
Version: v1.13.0

## Tasks
- [ ] still open
- [ ] planned thing #ai #v1.14.0
- [ ] much later #v1.15.0

---
### Done
- [x] shipped thing <!-- pr:1142 -->

## Backlog
- [ ] someday
";

fn finished() -> String {
    SHEET.replace("- [ ] still open\n", "")
}

// THE carry. Open and in-progress rows of the closing version are aimed at the next one,
// so the gate then passes on an empty version instead of being forced past.
#[test]
fn carry_aims_open_and_in_progress_rows_forward_in_place() {
    let s = SHEET.replace(
        "- [ ] still open",
        "- [ ] still open #v1.13.0\n- [/] half done",
    );
    let (out, moved) = carry_open(&s, (1, 13, 0), (1, 14, 0), &crate::epics::Index::default());
    assert_eq!(moved.len(), 2, "{out}");
    assert!(
        release_blocker(
            &out,
            "demo",
            (1, 13, 0),
            (1, 14, 0),
            &crate::epics::Index::default()
        )
        .is_none(),
        "{out}"
    );
    assert!(
        out.contains("- [ ] still open #v1.14.0 <!-- carried:1 -->"),
        "{out}"
    );
    assert!(
        out.contains("- [/] half done #v1.14.0 <!-- carried:1 -->"),
        "{out}"
    );
    assert!(
        out.contains("planned thing"),
        "the planned work stays: {out}"
    );
    assert!(
        !out.contains("#v1.13.0"),
        "the old tag must go or sweep drags it back:\n{out}"
    );
}

// NEGATIVE CONTROL: a row already aimed past the closing version is not carried.
#[test]
fn carry_leaves_a_row_aimed_later_alone() {
    let (out, moved) = carry_open(
        SHEET,
        (1, 13, 0),
        (1, 14, 0),
        &crate::epics::Index::default(),
    );
    assert_eq!(moved.len(), 1, "{out}");
    assert!(out.contains("- [ ] much later #v1.15.0\n"), "{out}");
}

#[test]
fn carried_work_is_not_sealed_in_the_note() {
    let (out, moved) = carry_open(
        SHEET,
        (1, 13, 0),
        (1, 13, 1),
        &crate::epics::Index::default(),
    );
    assert_eq!(moved.len(), 1);
    let (frozen, sheet) = rebuild_sheet(&out, (1, 13, 0), (1, 13, 1));
    assert!(!frozen.contains("still open"), "{frozen}");
    assert!(
        sheet.contains("- [ ] still open #v1.13.1 <!-- carried:1 -->"),
        "{sheet}"
    );
}

#[test]
fn carry_counts_up_inside_the_existing_marker() {
    let (l, n) = bump_carried("- [ ] x #v1.2.0 <!-- id:ar-9 carried:2 -->");
    assert_eq!(
        (l.as_str(), n),
        ("- [ ] x #v1.2.0 <!-- id:ar-9 carried:3 -->", 3)
    );
    let (l, n) = bump_carried("- [ ] x <!-- id:ar-9 -->");
    assert_eq!((l.as_str(), n), ("- [ ] x <!-- id:ar-9 carried:1 -->", 1));
}

#[test]
fn carry_on_a_finished_version_changes_nothing() {
    let f = finished();
    let (out, moved) = carry_open(&f, (1, 13, 0), (1, 14, 0), &crate::epics::Index::default());
    assert!(moved.is_empty());
    assert_eq!(out, f);
}

// A migrated changelog already sitting at versions/<cur>.md must survive the close-out.
#[test]
fn closeout_appends_below_an_existing_note_without_a_second_head() {
    let prior = "# demo\n\n## [1.13.0] - 2026-07-17\n- changelog line\n";
    let stamped = "# demo\nVersion: v1.13.0\n\n## Tasks\n- [x] shipped\n";
    let out = append_closeout(prior, stamped, "2026-09-17");
    assert!(out.starts_with(prior.trim_end()), "{out}");
    assert!(out.contains("## Close-out 2026-09-17"), "{out}");
    assert!(out.contains("- [x] shipped"), "{out}");
    assert!(!out.contains("Version:"), "{out}");
}

// THE gate. An unchecked task must not close with its version, or it survives only inside
// the frozen note, on no live list anywhere. If this test ever passes with `is_none()`,
// that behaviour is back.
#[test]
fn a_version_with_open_work_refuses_to_close() {
    let why = release_blocker(
        SHEET,
        "demo",
        (1, 13, 0),
        (1, 14, 0),
        &crate::epics::Index::default(),
    );
    let why = why.expect("an open task must block the release");
    assert!(
        why.contains("still open"),
        "it must name what is blocking: {why}"
    );
    assert!(why.contains("move"), "and how to move it on: {why}");
}

// The positive half: an empty version closes, and a CHECKED task is not "open".
#[test]
fn a_finished_version_closes() {
    assert!(release_blocker(
        &finished(),
        "demo",
        (1, 13, 0),
        (1, 14, 0),
        &crate::epics::Index::default()
    )
    .is_none());
}

// Work aimed at a LATER release is not work owed now.
#[test]
fn open_rows_aimed_later_do_not_block_the_release() {
    let s = finished();
    assert!(s.contains("- [ ] planned thing #ai"), "fixture sanity");
    assert!(release_blocker(
        &s,
        "demo",
        (1, 13, 0),
        (1, 14, 0),
        &crate::epics::Index::default()
    )
    .is_none());
}

#[test]
fn the_freeze_takes_the_closed_rows_and_nothing_else() {
    let (frozen, _) = rebuild_sheet(&finished(), (1, 13, 0), (1, 14, 0));
    assert!(frozen.contains("Version: v1.13.0"));
    assert!(frozen.contains("shipped thing"));
    assert!(
        !frozen.contains("v1.14.0"),
        "planned work is not a release record:\n{frozen}"
    );
    assert!(!frozen.contains("much later"), "{frozen}");
    assert!(!frozen.contains("someday"), "{frozen}");
}

// A row closed early for a later release is that release's record.
#[test]
fn a_closed_row_aimed_later_waits_for_its_release() {
    let s = finished().replace(
        "- [x] shipped thing <!-- pr:1142 -->",
        "- [x] shipped thing <!-- pr:1142 -->\n- [x] early #v1.14.0",
    );
    let (frozen, sheet) = rebuild_sheet(&s, (1, 13, 0), (1, 14, 0));
    assert!(!frozen.contains("early"), "{frozen}");
    assert!(sheet.contains("- [x] early #v1.14.0"), "{sheet}");
    assert!(!sheet.contains("shipped thing"), "{sheet}");
}

// `--force` closes a version over its open rows. They stay on the sheet.
#[test]
fn an_open_row_never_leaves_the_sheet() {
    let (frozen, sheet) = rebuild_sheet(SHEET, (1, 13, 0), (1, 14, 0));
    assert!(!frozen.contains("still open"), "{frozen}");
    assert!(sheet.contains("- [ ] still open"), "{sheet}");
}

#[test]
fn the_new_version_opens_with_the_rows_aimed_at_it() {
    let (_, sheet) = rebuild_sheet(&finished(), (1, 13, 0), (1, 14, 0));
    assert!(sheet.contains("Version: v1.14.0"), "{sheet}");
    let open = sheet::current_rows(&sheet, Some((1, 14, 0)));
    assert_eq!(open.len(), 1, "{sheet}");
    assert!(open[0].1.contains("planned thing"), "{sheet}");
}

// The rest of the roadmap is not collateral damage.
#[test]
fn the_rest_of_the_roadmap_and_the_backlog_survive_a_release() {
    let (_, sheet) = rebuild_sheet(&finished(), (1, 13, 0), (1, 14, 0));
    assert!(sheet.contains("- [ ] much later #v1.15.0"), "{sheet}");
    assert!(sheet.contains("## Backlog"), "{sheet}");
    assert!(sheet.contains("- [ ] someday"), "{sheet}");
    assert_eq!(sheet.matches("## Tasks").count(), 1, "{sheet}");
}

#[test]
fn next_steps_up_unless_renumbering() {
    let cur = (1, 16, 0);
    assert!(next_target_check((1, 17, 0), cur, false).is_ok());
    assert!(
        next_target_check((0, 5, 0), cur, false).is_err(),
        "down needs --renumber"
    );
    assert!(next_target_check((0, 5, 0), cur, true).is_ok());
    assert!(
        next_target_check(cur, cur, true).is_err(),
        "never reopen the open version"
    );
}

// Renumbering down lands the sheet on the lower version, closed work frozen.
#[test]
fn a_renumbered_release_opens_the_lower_version() {
    let plain = "# d\nVersion: v1.16.0\n\n## Tasks\n- [x] a\n";
    let (frozen, sheet) = rebuild_sheet(plain, (1, 16, 0), (0, 5, 0));
    assert!(frozen.contains("- [x] a"));
    assert!(sheet.contains("Version: v0.5.0"), "{sheet}");
    assert!(sheet::has_tasks(&sheet), "{sheet}");
}

#[test]
fn the_closed_work_does_not_come_back() {
    let plain = "# d\nVersion: v0.1.0\n\n## Tasks\n- [x] a\n";
    let (frozen, sheet) = rebuild_sheet(plain, (0, 1, 0), (0, 1, 1));
    assert!(frozen.contains("- [x] a"));
    assert!(sheet.contains("Version: v0.1.1"), "{sheet}");
    assert!(!sheet.contains("- [x] a"), "{sheet}");
}

#[test]
fn the_tag_is_stripped_from_open_done_and_later_rows() {
    let sheet = "# d\nVersion: v1.13.0\n\n## Tasks\n\
                     - [ ] stale preview #ai #high\n\
                     - [ ] 413 path unreachable #ai #high #v1.13.1\n\n---\n### Done\n\
                     - [x] upload 403 #ai #urgent <!-- pr:1149 -->\n";
    let (out, n) = strip_ai_tags(sheet);
    assert_eq!(n, 3, "open + later + done:\n{out}");
    assert!(!out.contains("#ai"), "{out}");
    // Everything else on the row survives: priority, release tag, proof stamp.
    assert!(out.contains("- [ ] stale preview #high"), "{out}");
    assert!(
        out.contains("- [x] upload 403 #urgent <!-- pr:1149 -->"),
        "{out}"
    );
    assert!(
        out.contains("- [ ] 413 path unreachable #high #v1.13.1"),
        "{out}"
    );
}

// NEGATIVE CONTROL: 13 of 16 live sheets carry no tag at all and must not be rewritten.
#[test]
fn a_sheet_with_no_ai_rows_is_reported_as_untouched() {
    let sheet = "# d\nVersion: v1.0.0\n\n## Tasks\n- [ ] plain #high\n";
    let (out, n) = strip_ai_tags(sheet);
    assert_eq!(n, 0);
    assert_eq!(
        out, sheet,
        "an untagged sheet must come back byte-identical"
    );
}

// NEGATIVE CONTROL: the trap that makes this a token match and not a substring one.
#[test]
fn the_aid_trap_survives_the_sweep() {
    let sheet = "# d\nVersion: v1.0.0\n\n## Tasks\n\
                     - [ ] restock the first #aid kit\n";
    let (out, n) = strip_ai_tags(sheet);
    assert_eq!(n, 0);
    assert_eq!(out, sheet);
}

// NEGATIVE CONTROL: prose is not a task. Only checkbox rows are rewritten, so a
// heading or a paragraph naming the tag is left exactly as written.
#[test]
fn prose_naming_the_tag_is_not_a_task_and_is_left_alone() {
    let sheet = "# d\nVersion: v1.0.0\nThe #ai lane is retired.\n\n\
                     ## Tasks\n- [ ] real row #ai\n";
    let (out, n) = strip_ai_tags(sheet);
    assert_eq!(n, 1);
    assert!(out.contains("The #ai lane is retired."), "{out}");
    assert!(out.contains("- [ ] real row\n"), "{out}");
}

#[test]
fn the_sweep_is_idempotent() {
    let sheet = "# d\nVersion: v1.0.0\n\n## Tasks\n- [ ] a #ai #high\n";
    let (once, n1) = strip_ai_tags(sheet);
    let (twice, n2) = strip_ai_tags(&once);
    assert_eq!((n1, n2), (1, 0));
    assert_eq!(once, twice);
}

/// A scratch project dir, unique per test and per thread.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "proj-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_agent_note_lands_under_agent_versions_not_flat() {
    // The shape the live agent sheet moves in beside: `agent/README.md` next to
    // `agent/versions/`. A flat `agent/<ver>.md` would put them in one dir.
    let dir = Path::new("/p");
    assert_eq!(
        agent_note_path(dir, "v1.13.0"),
        Path::new("/p/agent/versions/v1.13.0.md")
    );
}

#[test]
fn the_legacy_ai_dir_relocates_and_is_removed() {
    let dir = scratch("reloc");
    fs::create_dir_all(dir.join("ai")).unwrap();
    fs::write(dir.join("ai/v1.0.0.md"), "# old note\n").unwrap();
    fs::write(dir.join("ai/v1.1.0.md"), "# newer\n").unwrap();

    assert_eq!(relocate_ai_dir(&dir).unwrap(), 2);
    assert_eq!(
        fs::read_to_string(dir.join("agent/versions/v1.0.0.md")).unwrap(),
        "# old note\n",
        "content moves, not just the name"
    );
    assert!(dir.join("agent/versions/v1.1.0.md").exists());
    assert!(!dir.join("ai").exists(), "the emptied dir is removed");

    // Idempotent: a second run has nothing to do and must not fail.
    assert_eq!(relocate_ai_dir(&dir).unwrap(), 0);
    let _ = fs::remove_dir_all(&dir);
}

// THE NEGATIVE CONTROL. 10 of 16 live projects have no `ai/` dir at all, and the two
// Gigantic sheets are deliberately not on this model - a migration that touches them is
// a migration that ran on files it was never pointed at.
#[test]
fn a_project_with_no_ai_dir_is_left_completely_alone() {
    let dir = scratch("noai");
    fs::write(dir.join("README.md"), "# demo\nVersion: v0.1.0\n").unwrap();
    fs::create_dir_all(dir.join("versions")).unwrap();
    fs::write(dir.join("versions/v0.0.1.md"), "# frozen\n").unwrap();

    assert_eq!(relocate_ai_dir(&dir).unwrap(), 0);
    assert!(
        !dir.join("agent").exists(),
        "no dir conjured out of nothing"
    );
    assert!(dir.join("versions/v0.0.1.md").exists());
    assert_eq!(
        fs::read_to_string(dir.join("README.md")).unwrap(),
        "# demo\nVersion: v0.1.0\n",
        "the human's sheet is not a migration target"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_non_md_file_keeps_the_legacy_dir_alive() {
    // Removing the dir would take the stray file with it.
    let dir = scratch("stray");
    fs::create_dir_all(dir.join("ai")).unwrap();
    fs::write(dir.join("ai/v1.0.0.md"), "# note\n").unwrap();
    fs::write(dir.join("ai/scratch.txt"), "not mine to move\n").unwrap();

    assert_eq!(relocate_ai_dir(&dir).unwrap(), 1);
    assert!(dir.join("ai/scratch.txt").exists(), "stray file survives");
    assert!(dir.join("agent/versions/v1.0.0.md").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_collision_is_an_error_rather_than_a_silent_overwrite() {
    // The old file carries the history; picking one silently is how a version ends up
    // with two disagreeing agent records, which is what this layout exists to prevent.
    let dir = scratch("collide");
    fs::create_dir_all(dir.join("ai")).unwrap();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(dir.join("ai/v1.0.0.md"), "# the one with history\n").unwrap();
    fs::write(dir.join("agent/versions/v1.0.0.md"), "# newer, empty\n").unwrap();

    assert!(relocate_ai_dir(&dir).is_err());
    assert_eq!(
        fs::read_to_string(dir.join("ai/v1.0.0.md")).unwrap(),
        "# the one with history\n",
        "nothing is moved on the failing path"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_browser_reaches_a_frozen_agent_note_two_levels_down() {
    // `agent/versions/` is deeper than every other note dir; without the second hop the
    // browser shows a project's agent history as empty.
    let dir = scratch("browse");
    fs::write(dir.join("README.md"), "# demo\n").unwrap();
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::write(dir.join("agent/README.md"), "# demo - agent board\n").unwrap();
    fs::write(dir.join("agent/versions/v1.0.0.md"), "# frozen\n").unwrap();

    let mut out = Vec::new();
    collect_project_files(&dir, &mut out);
    let labels: Vec<&str> = out.iter().map(|(_, l)| l.as_str()).collect();
    assert!(labels.contains(&"README"), "{labels:?}");
    assert!(labels.contains(&"agent/README"), "{labels:?}");
    assert!(labels.contains(&"agent/versions/v1.0.0"), "{labels:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_release_tag_parses_trimmed_and_refuses_renumber() {
    assert_eq!(release_tag(None, true).unwrap(), None);
    assert_eq!(
        release_tag(Some(" v1.2.3 "), false).unwrap(),
        Some((1, 2, 3))
    );
    // NEGATIVE CONTROL: a tag with --renumber, or one that is no version, is refused.
    assert!(release_tag(Some("v1.2.3"), true).is_err());
    assert!(release_tag(Some("1.2"), false).is_err());
}

#[test]
fn a_tag_below_the_open_version_takes_nothing_that_rolls() {
    assert!(refuse_unplanned_rolls((1, 1, 1), (1, 2, 0), false).is_ok());
    // NEGATIVE CONTROL: a bump, --next or carry on a hotfix tag would be dropped, so it is refused.
    let e = refuse_unplanned_rolls((1, 1, 1), (1, 2, 0), true).unwrap_err();
    assert!(
        e.to_string()
            .contains("--tag v1.1.1 is below the open version v1.2.0"),
        "{e}"
    );
}

#[test]
fn the_next_version_must_sit_above_the_tag_that_closes_the_open_one() {
    assert!(check_next_above_tag(None, (1, 2, 0), (1, 2, 0)).is_ok());
    assert!(check_next_above_tag(Some((1, 2, 1)), (1, 3, 0), (1, 2, 0)).is_ok());
    // NEGATIVE CONTROL: a next at or below the tag would reopen what shipped.
    let e = check_next_above_tag(Some((1, 3, 0)), (1, 3, 0), (1, 2, 0)).unwrap_err();
    assert!(e.to_string().contains("not above the tag v1.3.0"), "{e}");
}

#[test]
fn a_frozen_note_takes_the_tag_head_the_rolled_rows_and_prs_of_both_lanes() {
    let body = "# demo\nVersion: v1.2.0\n\n## Tasks\n- [x] sheet row <!-- pr:11 -->\n- [ ] open row <!-- pr:99 -->\n";
    let rolled = vec!["- [x] rolled row <!-- pr:12 -->".to_string()];
    let agent = vec![
        "- [x] agent row <!-- pr:11 -->".to_string(),
        "- [x] agent other <!-- pr:13 -->".to_string(),
    ];
    let carried = vec![("- [ ] carried row".to_string(), 1)];
    let parts = |shipped, rolled: &[String]| {
        frozen_parts(
            body.to_string(),
            (shipped, (1, 2, 0), (1, 3, 0)),
            rolled,
            &agent,
            &carried,
        )
    };

    let (out, prs) = parts((1, 2, 1), &rolled);
    // Open rows name no shipped PR; a PR named on both lanes is listed once.
    assert_eq!(prs, "\n## PRs\n- pr:11\n- pr:12\n- pr:13\n");
    assert!(
        out.starts_with("# demo\nVersion: v1.2.1\nPlanned as: v1.2.0\n"),
        "{out}"
    );
    assert!(
        out.contains("<!-- pr:99 -->\n- [x] rolled row <!-- pr:12 -->\n"),
        "{out}"
    );
    assert!(out.contains("\n\nCarried to v1.3.0:\n"), "{out}");

    // NEGATIVE CONTROL: a note named for its own version and with nothing rolled keeps its head.
    let (out, prs) = parts((1, 2, 0), &[]);
    assert_eq!(prs, "\n## PRs\n- pr:11\n- pr:13\n");
    assert!(
        out.starts_with("# demo\nVersion: v1.2.0\n\n## Tasks\n"),
        "{out}"
    );
    assert!(
        !out.contains("rolled row") && !out.contains(PLANNED_AS),
        "{out}"
    );
}

#[test]
fn the_next_version_is_the_bump_or_the_checked_next() {
    let ix = crate::epics::Index::default();
    let cur = (1, 2, 0);
    // With no level and no closed feature, the derived bump is a patch and names nothing.
    assert_eq!(
        next_version_of(cur, &ix, None, None, false).unwrap(),
        ((1, 2, 1), None)
    );
    assert_eq!(
        next_version_of(cur, &ix, Some(Bump::Major), None, false).unwrap(),
        ((2, 0, 0), None)
    );
    assert_eq!(
        next_version_of(cur, &ix, Some(Bump::Patch), Some(" v1.4.0 "), false).unwrap(),
        ((1, 4, 0), None)
    );
    assert_eq!(
        next_version_of(cur, &ix, None, Some("v1.1.0"), true).unwrap(),
        ((1, 1, 0), None)
    );
    // NEGATIVE CONTROL: --renumber without --next, a bad --next, and a --next below the open
    // version without --renumber are refused.
    assert!(next_version_of(cur, &ix, None, None, true).is_err());
    assert!(next_version_of(cur, &ix, None, Some("1.4"), false).is_err());
    assert!(next_version_of(cur, &ix, None, Some("v1.1.0"), false).is_err());
}
