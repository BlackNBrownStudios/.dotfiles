use super::*;

#[test]
fn a_second_row_landing_the_same_pr_is_a_twin_whatever_its_type_and_words() {
    let board = "## Tasks\n\
            - [ ] feat(gameplay): land PR #2539 (branch agent-1-261113-225413, plan #size/m <!-- id:ucp-2190 -->\n\
            - [ ] feat(netcode): Re-gate and land PR #2827 (branch agent-4, Net3DPlayTests ping #pts/3 <!-- id:ucp-2524 -->\n\
            - [ ] feat(gameplay): Land acme/game#2630 (branch agent-5 <!-- id:ucp-2337 -->\n\
            - [ ] fix(ci): train.py has no path for a green-gated train (#2620 on 11-14: a flake) <!-- id:ucp-2333 -->\n\
            - [ ] chore(ci): verify the nightly after the merge #pr/acme/game/2700 <!-- id:ucp-2340 -->\n\
            - [ ] fix(git): merge #812 conflict markers left in the README <!-- id:ucp-2341 -->\n\
            - [x] chore(ci): land PR #1000 <!-- id:ucp-9 -->\n";
    let twin = |t: &str| pr_twin(board, t).map(|(l, n)| (md::row_id(l).unwrap(), n));
    let id = |s: &str, n: u64| Some((s.to_string(), n));
    assert_eq!(
        twin("feat(ci): land PR #2539 (branch agent-1, plan"),
        id("ucp-2190", 2539)
    );
    assert_eq!(
        twin("fix(ci): re-gate and land PR #2539 (worktree"),
        id("ucp-2190", 2539)
    );
    assert_eq!(
        twin("fix(netcode): Land #2827 (Net3D ping fix)"),
        id("ucp-2524", 2827)
    );
    assert_eq!(
        twin("chore(ci): regate #2827 after aws-burst-1"),
        id("ucp-2524", 2827)
    );
    assert_eq!(
        twin("feat(look): Re-gate and land acme/game#2630"),
        id("ucp-2337", 2630)
    );
    assert_eq!(
        twin("chore(ci): land PR 2827, held by the slot"),
        id("ucp-2524", 2827)
    );
    assert_eq!(
        twin("chore(ci): land PR#2539"),
        id("ucp-2190", 2539),
        "PR glued to its number"
    );
    assert_eq!(
        twin("chore(ci): land PR #2630"),
        None,
        "one row names a repo and the other does not: kept apart"
    );
    assert_eq!(
        twin("chore(ci): land PR #2700"),
        None,
        "a #pr/ tag gates a row on the PR; it does not land it"
    );
    assert_eq!(
        twin("chore(ci): land PR #812"),
        None,
        "merge is not a landing verb"
    );
    assert_eq!(
        twin("fix(ci): re-gate and land PR #2620"),
        None,
        "#2620 is only cited"
    );
    assert_eq!(twin("chore(ci): land PR #1000"), None, "a closed row");
    assert_eq!(
        twin("feat(ci): land other-repo#2630"),
        None,
        "another repo's #2630: both rows name a repo and they differ"
    );
    assert_eq!(
        twin("fix(ci): the gate reads #2539 as stale"),
        None,
        "does not land it"
    );
}

#[test]
fn landed_pr_reads_the_landing_phrases() {
    let pr = |l: &str| landed_pr(&format!("- [ ] {l}"));
    assert_eq!(
        pr("feat(ci): Land platform PR #1594 (branch x)"),
        Some((Some("platform".into()), 1594))
    );
    assert_eq!(
        pr("chore(ci): land train #2230: #2217 #2218"),
        Some((None, 2230))
    );
    assert_eq!(
        pr("fix(ci): re-land #440 KillMode=mixed"),
        Some((None, 440))
    );
    assert_eq!(
        pr("chore(ci): land ucp-1777 (PR #2266), Checks refused"),
        Some((Some("ucp-1777".into()), 2266)),
        "the word before PR qualifies it"
    );
    assert_eq!(pr("docs(ci): land the ci.md note (#1997)"), None);
    assert_eq!(
        pr("chore(ci): land #12 #pr/owner/repo/12"),
        Some((None, 12))
    );
    assert_eq!(pr("feat(x): y #pr/owner/repo/12"), None, "a gate tag alone");
    assert_eq!(pr("chore(ci): land PR #abc then #5"), None);
}

#[test]
fn a_near_duplicate_is_the_same_type_and_most_title_words() {
    let board = "## Tasks\n- [ ] fix(ui): the pause menu flickers on resume #size/s <!-- id:sc-4 -->\n- [x] fix(ui): closed rows are never twins of anything\n";
    assert!(
        near_twin(board, "fix(ui): Pause menu flickers on resume #size/m").is_some(),
        "4 of 5 words shared, case and tags aside"
    );
    assert!(
        near_twin(
            board,
            "fix(ui): pause menu flickers on resume again #size/s"
        )
        .is_none(),
        "4 of 6 is under the bar: a false twin would drop a real row"
    );
    assert!(
        near_twin(board, "feat(ui): pause menu flickers on resume #size/s").is_none(),
        "another type"
    );
    assert!(
        near_twin(board, "fix(ui): pause menu crashes on load #size/s").is_none(),
        "half the words"
    );
    assert!(
        near_twin(board, "fix(ui): closed rows are never twins of anything").is_none(),
        "a closed row"
    );
    assert!(
        near_twin(
            board,
            "fix(menu): the pause menu flickers on resume #size/s"
        )
        .is_some(),
        "triage re-scoped the area: the same words in another area are still the row"
    );
    assert!(
        near_twin(board, "fix(menu): the pause menu crashes on load #size/s").is_none(),
        "another area and other words file"
    );
    let kpi = "## Tasks\n- [ ] check(kpi): no_pr_rate past threshold: 7d 0.3 (28d 0.2, max 0.1) #size/s\n";
    assert!(
        near_twin(
            kpi,
            "check(kpi): retry_rate past threshold: 7d 0.5 (28d 0.4, max 0.2) #size/s"
        )
        .is_none(),
        "templated rows for two KPIs are two rows"
    );
    let unit = "## Tasks\n- [ ] fix(unit): agentctl@inbox-plan.service failed: exit 1, see the journal #size/s\n";
    assert!(
            near_twin(
                unit,
                "fix(recovery): agentctl@nightly-measure.service failed: exit 1, see the journal #size/s"
            )
            .is_none(),
            "a templated row for another unit files, whatever its area"
        );
    assert!(
        near_twin(
            unit,
            "fix(recovery): agentctl@inbox-plan.service failed: exit 1, see the journal #size/s"
        )
        .is_some(),
        "the same unit re-scoped is still the row"
    );
    let watch = "## Tasks\n- [ ] check(recovery): watch claude-spend-hourly is red; fix: read where the red is watched, fix the cause #size/s\n";
    assert!(
            near_twin(
                watch,
                "check(telemetry): watch source-pace is red; fix: read where the red is watched, fix the cause #size/s"
            )
            .is_none(),
            "a hyphenated watch name is a name"
        );
    let queue = "## Tasks\n- [ ] check(kpi): queue 12m old, 3 checks failing on agent-runtime; read the dispatch log and fix the oldest cause #size/s\n";
    assert!(
            near_twin(
                queue,
                "check(kpi): queue 15m old, 3 checks failing on agent-runtime; read the dispatch log and fix the oldest cause #size/s"
            )
            .is_some(),
            "a row whose readings moved is still the row"
        );
    let names = |t: &str| {
        let mut n: Vec<String> = names(&format!("- [ ] {t}")).into_iter().collect();
        n.sort();
        n
    };
    assert_eq!(
        names("fix(x): 2 checks, 7d 0.3, 3/5, -3 and 12:30 on b1 via claude:sonnet 2026-11-21"),
        ["2026-11-21", "b1", "claude:sonnet"],
        "counts, readings, ratios, signs and times are not names; builds, lanes and dates are"
    );
}

#[test]
fn the_next_pass_of_a_series_is_its_own_row() {
    let mut n: Vec<String> = names("- [ ] chore(x): pass 9: phase 2, exit 1 for 3 days")
        .into_iter()
        .collect();
    n.sort();
    assert_eq!(
        n,
        ["pass 9", "phase 2"],
        "the ordinal after a series word is a name; a count after any other word is not"
    );
    // ar-9798: the next pass of an analysis stream is queued while the current pass's row is open.
    let pass = "## Tasks\n- [/] usage-cleanup pass 9: run the usage-cleanup skill; the baseline is <!-- id:ar-8266 -->\n";
    assert!(
        near_twin(
            pass,
            "usage-cleanup pass 10: run the usage-cleanup skill; the baseline is"
        )
        .is_none(),
        "the next pass is its own row, though the short number drops out of its words"
    );
    assert!(
        near_twin(
            pass,
            "usage-cleanup pass 9: run the usage-cleanup skill; the baseline was"
        )
        .is_some(),
        "NEGATIVE CONTROL: the same pass reworded is still the row"
    );
}

#[test]
fn a_keyed_add_is_a_near_twin_only_of_a_row_under_its_own_key() {
    let route = "firing, alertmanager-fleet tripped since 2026-11-26, expected: no fleet=fix alert, evidence: watch-companion-loop list --long alertmanager-fleet #size/s #high";
    let board = format!("## Tasks\n- [ ] check(alert): NodeQuarantined razer {route}\n");
    let path = Path::new("board.md");
    let asus = format!("check(alert): NodeQuarantined asus {route}");
    // NEGATIVE CONTROL: unkeyed, the same alert on another host is the razer row's near twin
    assert!(refuse_twin(path, &board, &asus, None));
    assert!(
        !refuse_twin(
            path,
            &board,
            &asus,
            Some("check(alert): NodeQuarantined asus firing")
        ),
        "another key's row is no twin"
    );
    let moved = format!("check(alert): NodeQuarantined razer still {route}");
    assert!(
        refuse_twin(
            path,
            &board,
            &moved,
            Some("Check(alert): NodeQuarantined razer firing")
        ),
        "a near twin under the same key, in any case, is still refused"
    );
    assert_eq!(
        Writer::human().keyed(Some("  ".into())).key,
        None,
        "a blank --key keys nothing"
    );
}

// Ids never come back after the row that held the highest one leaves the project.
#[test]
fn the_id_high_water_outlives_the_row_that_set_it() {
    let dir = std::env::temp_dir().join(format!("ptask-hw-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    note_ids(&dir, &["- [ ] a <!-- id:ar-41 -->".to_string()]).unwrap();
    note_ids(&dir, &["- [ ] b <!-- id:ar-7 -->".to_string()]).unwrap();
    assert_eq!(fs::read_to_string(dir.join(IDS)).unwrap(), "id:ar-41\n");
    assert_eq!(
        next_id(&dir, "ar"),
        "ar-42",
        "no sheet holds ar-41 any more"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn done_rows_are_top_level_checked_rows_with_their_children() {
    let lines: Vec<&str> = BOARD.lines().collect();
    let rows: Vec<Vec<&str>> = done_rows(BOARD)
        .into_iter()
        .map(|r| lines[r].to_vec())
        .collect();
    assert_eq!(
        rows,
        vec![
            vec![
                "- [x] shipped row #high <!-- pr:12 -->",
                "  - with a note under it"
            ],
            vec!["- [x] second shipped row"],
        ]
    );
}

// ar-6527: a validate row's brief opens with a paragraph, a blank, then its steps. The
// archive took the row up to the blank, and the steps stayed on the sheet under the row
// above it (ar-4554), so its next item's brief carried every one.
#[test]
fn a_done_rows_brief_moves_whole_past_a_paragraph_break() {
    let sheet = "## Tasks\n- [/] open row <!-- id:x-1 -->\n  its own brief\n\
- [x] check(validate): x-9 <!-- id:x-2 done:2026-11-28 -->\n  This is a review.\n\n\
\x20 1. Work at the PR's head.\n  2. Land it.\n\n- [x] next done <!-- id:x-3 -->\n";
    let lines: Vec<&str> = sheet.lines().collect();
    let rows: Vec<Vec<&str>> = done_rows(sheet)
        .into_iter()
        .map(|r| lines[r].to_vec())
        .collect();
    assert_eq!(
        rows,
        vec![
            vec![
                "- [x] check(validate): x-9 <!-- id:x-2 done:2026-11-28 -->",
                "  This is a review.",
                "",
                "  1. Work at the PR's head.",
                "  2. Land it.",
            ],
            vec!["- [x] next done <!-- id:x-3 -->"],
        ]
    );
    let at: Vec<std::ops::Range<usize>> = done_rows(sheet);
    let kept = cut_rows(sheet, &at);
    assert!(!kept.contains("Work at the PR's head"), "{kept}");
    assert!(kept.contains("id:x-1 -->\n  its own brief\n"), "{kept}");
}

#[test]
fn done_rows_join_the_end_of_their_section() {
    let note = "# n\n\n## Notes\n";
    let once = append_done_rows(note, "Done rows", &["- [x] one".to_string()]);
    assert!(
        once.ends_with("## Notes\n\n## Done rows\n- [x] one\n"),
        "{once}"
    );
    let twice = append_done_rows(&once, "Done rows", &["- [x] two".to_string()]);
    assert!(
        twice.ends_with("## Done rows\n- [x] one\n- [x] two\n"),
        "{twice}"
    );
}

#[test]
fn archive_moves_done_rows_to_the_versions_note_the_proof_is_in() {
    let root = std::env::temp_dir().join(format!("ptask-archive-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\nVersion: v0.3.0 #beta\n\n## Tasks\n- [ ] human row\n",
    )
    .unwrap();
    let board = BOARD.to_string();
    fs::write(dir.join("agent/README.md"), &board).unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    assert!(archive(&p, &log, "demo", false, Lane::Human).is_err());
    archive(&p, &log, "demo", true, Lane::Agent).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("agent/README.md")).unwrap(),
        board
    );

    archive(&p, &log, "demo", false, Lane::Agent).unwrap();
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert_eq!(
            board,
            "# demo - agent board\nVersion: v0.0.1\n\n## Tasks\n### Board\n- [ ] open row #high\n- [ ] open parent\n  - [x] a done subtask stays with its parent\n\n---\n### Done\n"
        );
    let note = fs::read_to_string(dir.join("agent/versions/v0.3.0.md")).unwrap();
    assert!(
            note.ends_with("## Done rows\n- [x] shipped row #high <!-- pr:12 -->\n  - with a note under it\n- [x] second shipped row\n"),
            "{note}"
        );
    // nothing left to move is not an error
    assert_eq!(archive(&p, &log, "demo", false, Lane::Agent).unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

// The roll-off of the agent board files the closed row in the human sheet's open version,
// the note the window reads, not in v0.0.1 because the board has no Version line.
#[test]
fn an_agent_board_roll_off_lands_in_the_open_versions_note() {
    let (root, dir) = board_project("rolloff", "v0.3.0");
    let ctx = sweep_ctx(&dir, Lane::Agent, OLD_DONE_BOARD, false);
    assert_eq!(ctx.open, Some((0, 3, 0)));
    let t = tidy(&dir, "demo", Lane::Agent, OLD_DONE_BOARD, &ctx, None, false).unwrap();
    assert_eq!(t.archived, 1);
    let note = fs::read_to_string(dir.join("agent/versions/v0.3.0.md")).unwrap();
    assert!(note.contains("id:d-1"), "{note}");
    assert!(!dir.join("agent/versions/v0.0.1.md").exists());
    // the window's closed count reads the note through `note_done_rows`
    let closed = note_done_rows(&note);
    assert!(closed.iter().any(|l| l.contains("id:d-1")), "{closed:?}");
    let _ = fs::remove_dir_all(&root);
}

// A done row aimed at a later version waits on the board for it, as on the human sheet.
#[test]
fn an_agent_board_keeps_a_done_row_aimed_at_a_later_version() {
    let (root, dir) = board_project("later", "v0.3.0");
    let board =
        format!("{OLD_DONE_BOARD}- [x] later one #v0.4.0 <!-- id:d-2 done:2020-01-01 -->\n");
    let ctx = sweep_ctx(&dir, Lane::Agent, &board, false);
    let t = tidy(&dir, "demo", Lane::Agent, &board, &ctx, None, false).unwrap();
    assert_eq!(t.archived, 1);
    assert!(t.content.contains("id:d-2") && !t.content.contains("id:d-1"));
    let _ = fs::remove_dir_all(&root);
}

// Negative control: a project whose open version is v0.0.1 still archives into v0.0.1.
#[test]
fn a_project_at_v0_0_1_still_archives_into_v0_0_1() {
    let (root, dir) = board_project("v001", "v0.0.1");
    let ctx = sweep_ctx(&dir, Lane::Agent, OLD_DONE_BOARD, false);
    assert_eq!(ctx.open, Some((0, 0, 1)));
    tidy(&dir, "demo", Lane::Agent, OLD_DONE_BOARD, &ctx, None, false).unwrap();
    let note = fs::read_to_string(dir.join("agent/versions/v0.0.1.md")).unwrap();
    assert!(note.contains("id:d-1"), "{note}");
    let _ = fs::remove_dir_all(&root);
}

// The rows misfiled into v0.0.1 since the window opened move to the open note; older ones,
// rows with no day, and a project at v0.0.1 stay.
#[test]
fn rehome_moves_only_the_rows_closed_since_the_window_opened() {
    let (root, dir) = board_project("rehome", "v0.3.0");
    let versions = dir.join("agent/versions");
    fs::create_dir_all(&versions).unwrap();
    fs::create_dir_all(dir.join("sprints")).unwrap();
    fs::write(
            dir.join("sprints/v0.3.0.md"),
            "# demo v0.3.0 sprint\n\n## Committed\n<!-- window: opened=2026-11-19 due=2026-11-19 -->\n- a row <!-- id:c-1 -->\n<!-- /window -->\n",
        )
        .unwrap();
    fs::write(
            versions.join("v0.0.1.md"),
            "# demo v0.0.1 - agent notes\n\n## Notes\n\n## Done rows\n- [x] old <!-- id:o-1 done:2026-11-01 -->\n- [x] new <!-- id:n-1 done:2026-11-19 -->\n  - a child line\n- [x] undated <!-- id:u-1 -->\n",
        )
        .unwrap();
    assert_eq!(rehome_rows(&dir, "demo", true).unwrap(), 1);
    assert!(fs::read_to_string(versions.join("v0.0.1.md"))
        .unwrap()
        .contains("id:n-1"));
    assert_eq!(rehome_rows(&dir, "demo", false).unwrap(), 1);
    let from = fs::read_to_string(versions.join("v0.0.1.md")).unwrap();
    assert!(from.contains("id:o-1") && from.contains("id:u-1"), "{from}");
    assert!(
        !from.contains("id:n-1") && !from.contains("a child line"),
        "{from}"
    );
    let to = fs::read_to_string(versions.join("v0.3.0.md")).unwrap();
    assert!(
        to.contains("id:n-1") && to.contains("  - a child line"),
        "{to}"
    );
    // a second run has nothing left to move
    assert_eq!(rehome_rows(&dir, "demo", false).unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

// ar-6522: a row reopened under a parent that closed meanwhile moves under the nearest open
// row above it, or loses #of/ when none is; an open parent, or another project's, stays.
#[test]
fn reopen_moves_a_row_off_a_parent_that_closed_meanwhile() {
    let root = std::env::temp_dir().join(format!("ptask-reopen-parent-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
        dir.join("README.md"),
        "# demo\n\n## Tasks\n- [ ] epic(core): the epic <!-- id:dm-1 -->\n",
    )
    .unwrap();
    fs::write(
            dir.join("agent/README.md"),
            "# demo - agent board\n\n## Tasks\n\
             - [x] feat(a): split parent #size/m #of/dm-1 <!-- id:dm-2 dropped: split into dm-6 -->\n\
             - [x] chore(a): pin bump #size/s #of/dm-2 <!-- id:dm-3 dropped: on the sheet -->\n  goal: g\n  check: c\n\
             - [x] feat(b): lone parent #size/m <!-- id:dm-4 dropped: stale -->\n\
             - [x] chore(b): under the lone one #size/s #of/dm-4 <!-- id:dm-5 dropped: on the sheet -->\n  goal: g\n  check: c\n\
             - [ ] feat(a): the split row #size/s #of/dm-1 <!-- id:dm-6 -->\n\
             - [x] chore(c): under an open row #size/s #of/dm-6 <!-- id:dm-7 dropped: x -->\n  goal: g\n  check: c\n\
             - [x] chore(d): under another project #size/s #of/zz-9 <!-- id:dm-8 dropped: x -->\n  goal: g\n  check: c\n\
             - [x] feat(e): closed, under another project #size/m #of/zz-9 <!-- id:dm-9 dropped: x -->\n\
             - [x] chore(e): under it #size/s #of/dm-9 <!-- id:dm-10 dropped: x -->\n  goal: g\n  check: c\n",
        )
        .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    for id in ["dm-3", "dm-5", "dm-7", "dm-8", "dm-10"] {
        assert_eq!(
            reopen(&p, &log, "demo", id, "false close", Lane::Agent).unwrap(),
            0,
            "{id}"
        );
    }
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    let row = |id: &str| {
        board
            .lines()
            .find(|l| l.contains(&format!("id:{id} ")))
            .unwrap_or_default()
            .to_string()
    };
    assert!(
        row("dm-3").contains("#of/dm-1") && !row("dm-3").contains("#of/dm-2"),
        "{board}"
    );
    assert!(
        !row("dm-5").contains("#of/"),
        "no open row above dm-4: {board}"
    );
    assert!(
        row("dm-7").contains("#of/dm-6"),
        "an open parent stays: {board}"
    );
    assert!(
        row("dm-8").contains("#of/zz-9"),
        "another project's parent stays: {board}"
    );
    assert!(
        row("dm-10").contains("#of/dm-9"),
        "a chain that leaves the project is left as written: {board}"
    );
    let events = fs::read_to_string(crate::ingest::path(&p)).unwrap_or_default();
    assert!(
        events
            .lines()
            .any(|l| l.contains("\"tagged\"") && l.contains("-#of/dm-2 +#of/dm-1")),
        "the move is recorded with its why: {events}"
    );
    let _ = fs::remove_dir_all(&root);
}

// A project whose plan row dm-2 closed into a version note (as ar-7103 sat in v0.1.0.md's place),
// with open rows dm-6 under the epic and dm-7 unlinked, and a lone closed dm-4; and another
// project whose ot-2 closed under its open ot-1, beside a lone dropped ot-3.
fn closed_parent_fixture(tag: &str) -> (PathBuf, Profile, PathBuf) {
    let root = std::env::temp_dir().join(format!("ptask-closed-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    let other = projects.join("other");
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    fs::create_dir_all(other.join("agent")).unwrap();
    let index = root.join("lab/projects/index.md");
    let files = [
        (other.join("summary.md"), "# other\n"),
        (
            other.join("agent/README.md"),
            "# other - agent board\n\n## Tasks\n\
             - [ ] feat(x): an open row in another project #size/s <!-- id:ot-1 -->\n\
             - [x] feat(y): closed under ot-1 #size/s #of/ot-1 <!-- id:ot-2 done:2026-11-30 pr:x#4 -->\n\
             - [x] feat(z): closed and lone #size/s <!-- id:ot-3 dropped: x -->\n",
        ),
        (index.clone(), "## Current\n- [[lab/projects/current/demo/summary|demo]]\n"),
        (dir.join("summary.md"), "# demo\n"),
        (dir.join("README.md"), "# demo\n\n## Tasks\n- [ ] epic(core): the epic <!-- id:dm-1 -->\n"),
        (
            dir.join("agent/README.md"),
            "# demo - agent board\n\n## Tasks\n\
             - [ ] feat(a): an open row #size/s #of/dm-1 <!-- id:dm-6 -->\n\
             - [ ] feat(b): another open row #size/s <!-- id:dm-7 -->\n\
             - [x] feat(c): lone and closed #size/m <!-- id:dm-4 done:2026-11-30 pr:x#1 -->\n\
             - [x] feat(f): closed under dm-7 #size/s #of/dm-7 <!-- id:dm-8 done:2026-11-30 pr:x#3 -->\n\
             - [ ] feat(g): left under the closed plan row #size/s #of/dm-2 <!-- id:dm-11 -->\n\
             - [ ] feat(h): left under the lone closed one #size/s #of/dm-4 <!-- id:dm-12 -->\n",
        ),
        (
            dir.join("agent/versions/v0.1.0.md"),
            "- [x] feat(a): the plan row #of/dm-1 <!-- id:dm-2 done:2026-11-30 pr:x#2 -->\n",
        ),
    ];
    for (path, text) in files {
        fs::write(path, text).unwrap();
    }
    p.projects = Some(projects);
    p.project_index = Some(index);
    (root, p, dir)
}

// A row added or filed under a parent that already closed goes under the open row above it, or
// off it when none is open: ar-7162 was added #of/ar-7103 three hours after ar-7103 closed
// (ar-6522), the third verb to leave an open row under a closed one after reopen and move. The
// same holds for a parent in another project, judged in that project's tree: hc-1484 was filed
// #of/ar-6357, agent-runtime's, four days after it closed (ar-6522, the fourth trip).
#[test]
fn a_new_row_is_never_linked_under_a_closed_parent() {
    let (root, p, dir) = closed_parent_fixture("add");
    let texts: Vec<String> = [
        "feat(a): P6 of the plan #of/dm-2",
        "feat(c): under the lone one #of/dm-4",
        "feat(d): under an open row #of/dm-6",
        "feat(e): under a row no project holds #of/zz-9",
        "feat(f): under another project's closed row #of/ot-2",
        "feat(g): under another project's lone closed row #of/ot-3",
        "feat(h): under another project's open row #of/ot-1",
    ]
    .map(String::from)
    .to_vec();
    let added = new_rows(&p, "demo", &dir, &texts, None, None, &[], &[]).unwrap();
    assert!(
        added[0].contains("#of/dm-1") && !added[0].contains("#of/dm-2"),
        "{added:?}"
    );
    assert!(
        !added[1].contains("#of/"),
        "no open row above dm-4: {added:?}"
    );
    assert!(
        added[2].contains("#of/dm-6"),
        "an open parent stays: {added:?}"
    );
    assert!(
        added[3].contains("#of/zz-9"),
        "a parent no tree holds stays as written: {added:?}"
    );
    assert!(
        added[4].contains("#of/ot-1") && !added[4].contains("#of/ot-2"),
        "another project's closed parent moves to the open row above it: {added:?}"
    );
    assert!(
        !added[5].contains("#of/"),
        "no open row above another project's ot-3: {added:?}"
    );
    assert!(
        added[6].contains("#of/ot-1"),
        "another project's open parent stays: {added:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

// `tag --add of/<closed>` re-parents by the same rule, never onto the row itself, and a tag that
// is left with nothing to write writes nothing.
#[test]
fn tag_never_links_a_row_under_a_closed_parent() {
    let (root, p, dir) = closed_parent_fixture("tag");
    let log = Logger::new(root.join(".state/log"), false);
    let tag_row = |id: &str, add: &str| {
        let pick = Pick::new(id, false).unwrap();
        let add = [add.to_string()];
        tag(
            &p,
            &log,
            "demo",
            &pick,
            &add,
            &[],
            Lane::Agent,
            &Writer::human(),
        )
        .unwrap()
    };
    assert_eq!(tag_row("dm-7", "of/dm-2"), 0);
    let sheet = || fs::read_to_string(dir.join("agent/README.md")).unwrap();
    let before = sheet();
    assert_eq!(tag_row("dm-6", "of/dm-4"), 1, "nothing to tag");
    assert_eq!(sheet(), before, "a refused tag writes nothing");
    assert_eq!(
        tag_row("dm-7", "of/dm-8"),
        0,
        "dm-8's open row above is dm-7 itself"
    );
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    let row = |id: &str| {
        board
            .lines()
            .find(|l| l.contains(&format!("id:{id} ")))
            .unwrap_or_default()
            .to_string()
    };
    assert!(
        row("dm-7").contains("#of/dm-1") && !row("dm-7").contains("#of/dm-2"),
        "{board}"
    );
    assert!(!row("dm-7").contains("#of/dm-7"), "{board}");
    assert!(
        row("dm-6").contains("#of/dm-1") && !row("dm-6").contains("#of/dm-4"),
        "{board}"
    );
    let _ = fs::remove_dir_all(&root);
}

// A row tagged with the closed parent it already names moves off it, onto the open row above or
// unlinked when none is open, and keeps one link: it kept both (ar-6522).
#[test]
fn tag_moves_a_row_off_the_closed_parent_it_already_names() {
    let (root, p, dir) = closed_parent_fixture("tag-own");
    let log = Logger::new(root.join(".state/log"), false);
    let tag_row = |id: &str, add: &[&str]| {
        let pick = Pick::new(id, false).unwrap();
        let add: Vec<String> = add.iter().map(|t| t.to_string()).collect();
        let w = Writer::human();
        tag(&p, &log, "demo", &pick, &add, &[], Lane::Agent, &w).unwrap()
    };
    assert_eq!(tag_row("dm-11", &["of/dm-2"]), 0);
    assert_eq!(tag_row("dm-12", &["of/dm-4", "go"]), 0, "beside a tag");
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    let row = |id: &str| {
        board
            .lines()
            .find(|l| l.contains(&format!("id:{id} ")))
            .unwrap_or_default()
    };
    assert!(
        row("dm-11").contains("#of/dm-1") && !row("dm-11").contains("#of/dm-2"),
        "{board}"
    );
    assert!(
        !row("dm-12").contains("#of/") && row("dm-12").contains("#go"),
        "no open row above dm-4: {board}"
    );
    let _ = fs::remove_dir_all(&root);
}

// A false close undone: the row opens again with its proof off, in place on the board or
// moved back from the version note it was archived into, its detail lines with it.
#[test]
fn reopen_undoes_a_close_on_the_board_and_from_the_archive() {
    let root = std::env::temp_dir().join(format!("ptask-reopen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
            dir.join("agent/README.md"),
            "# demo - agent board\n\n## Tasks\n- [ ] fix(a): open #size/s <!-- id:dm-1 -->\n- [x] fix(b): closed done:2026 #size/s <!-- id:dm-2 done:2026-11-07 pr:652 commit:24d818eb99fc -->\n  goal: g\n  check: c\n",
        )
        .unwrap();
    fs::write(
            dir.join("agent/versions/v0.1.0.md"),
            "# demo v0.1.0\n\n## Done rows\n- [x] fix(c): kept #size/s <!-- id:dm-3 done:2026-11-06 pr:9 -->\n- [x] fix(d): wrong #size/m <!-- id:dm-4 done:2026-11-07 unverified: no pr -->\n  goal: g\n  check: c\n  - a detail under it\n- [x] fix(e): dropped #size/s <!-- id:dm-5 dropped: stale -->\n",
        )
        .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    assert!(
        reopen(&p, &log, "demo", "dm-2", " ", Lane::Agent).is_err(),
        "a why is required"
    );
    assert!(
        reopen(&p, &log, "demo", "two", "x", Lane::Agent).is_err(),
        "an id is required"
    );
    assert_eq!(
        reopen(&p, &log, "demo", "dm-1", "x", Lane::Agent).unwrap(),
        1,
        "an open row is not closed"
    );
    assert_eq!(
        reopen(&p, &log, "demo", "dm-2", "wrong PR", Lane::Human).unwrap(),
        0,
        "an agent board row reopens without --agent: the id names one row in either lane"
    );
    assert_eq!(
        reopen(&p, &log, "demo", "dm-4", "wrong PR", Lane::Agent).unwrap(),
        0,
        "an archived row reopens on its own lane"
    );
    let events = fs::read_to_string(crate::ingest::path(&p)).unwrap_or_default();
    assert!(
        events.lines().any(|l| l.contains("\"reopened\"")
            && l.contains("\"dm-2\"")
            && l.contains("\"why\":\"wrong PR\"")),
        "the reopen event keeps its why for `notes log --id`: {events}"
    );
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert_eq!(
            unstamped(&board, &["dm-2", "dm-4"]),
            "# demo - agent board\n\n## Tasks\n### Board\n- [ ] fix(d): wrong #size/m <!-- id:dm-4 -->\n  goal: g\n  check: c\n  - a detail under it\n- [ ] fix(a): open #size/s <!-- id:dm-1 -->\n- [ ] fix(b): closed done:2026 #size/s <!-- id:dm-2 -->\n  goal: g\n  check: c\n\n---\n### Done\n"
        );
    let note = fs::read_to_string(dir.join("agent/versions/v0.1.0.md")).unwrap();
    assert_eq!(
            note,
            "# demo v0.1.0\n\n## Done rows\n- [x] fix(c): kept #size/s <!-- id:dm-3 done:2026-11-06 pr:9 -->\n- [x] fix(e): dropped #size/s <!-- id:dm-5 dropped: stale -->\n"
        );
    let _ = fs::remove_dir_all(&root);
}

// On one sheet an agent row archived before the merge carries no `#owner/` tag: reopened, it comes
// back owned by the agent lane, or fleet-triage's read of that lane misses it and files a twin
// the board refuses on every pass (ar-10266).
#[test]
fn reopen_from_the_archive_on_one_sheet_keeps_the_rows_lane() {
    let root = std::env::temp_dir().join(format!("ptask-reopen-one-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(dir.join("README.md"), "# demo\nSheet: one\n\n## Tasks\n").unwrap();
    fs::write(
            dir.join("agent/versions/v0.1.0.md"),
            "# demo v0.1.0\n\n## Done rows\n- [x] fix(d): wrong #size/m <!-- id:dm-4 done:2026-11-07 pr:9 -->\n  goal: g\n  check: c\n\n## Sheet done rows\n- [x] mine #size/s <!-- id:dm-6 done:2026-11-07 -->\n",
        )
        .unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    assert_eq!(
        reopen(&p, &log, "demo", "dm-4", "wrong PR", Lane::Human).unwrap(),
        0
    );
    // NEGATIVE CONTROL: a human row from the sheet's archive comes back with no owner tag.
    assert_eq!(
        reopen(&p, &log, "demo", "dm-6", "not done", Lane::Human).unwrap(),
        0
    );
    let sheet = fs::read_to_string(dir.join("README.md")).unwrap();
    let row = |id: &str| {
        sheet
            .lines()
            .find(|l| l.contains(&format!("id:{id} ")))
            .unwrap_or_default()
            .to_string()
    };
    assert!(
        row("dm-4").starts_with("- [ ] fix(d): wrong #size/m #owner/agent <!--"),
        "{sheet}"
    );
    assert!(
        row("dm-6").starts_with("- [ ] mine #size/s <!--"),
        "{sheet}"
    );
    assert_eq!(
        crate::agent_sheet::row_lane(&row("dm-4"), Lane::Human, true),
        Lane::Agent
    );
    let _ = fs::remove_dir_all(&root);
}

// `board` with the `reopened:` tokens off, once each row in `ids`, and only those, carries one to
// the UTC second: a host whose chain event log lacks the reopen reads it there (ar-6521).
fn unstamped(board: &str, ids: &[&str]) -> String {
    for row in board.lines().filter(|l| l.contains("<!--")) {
        let stamp = crate::md::marker_token(row, "reopened:")
            .and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%SZ").ok());
        let id = crate::md::row_id(row).unwrap_or_default();
        assert_eq!(stamp.is_some(), ids.contains(&id.as_str()), "{row}");
    }
    board
        .lines()
        .map(|l| crate::md::remove_marker_token(l, "reopened:") + "\n")
        .collect()
}

// A row opens again with what the close stamped off and the reopen's own stamp on, which
// replaces an earlier reopen's.
#[test]
fn unclose_opens_the_row_and_stamps_the_reopen() {
    let at = chrono::DateTime::parse_from_rfc3339("2026-12-02T11:20:22Z")
        .unwrap()
        .to_utc();
    let stamp = reopened_token(at);
    assert_eq!(stamp, "reopened:2026-12-02T11:20:22Z");
    assert_eq!(
        unclose("- [x] t <!-- done:2026-11-07 pr:1 -->", &stamp),
        "- [ ] t <!-- reopened:2026-12-02T11:20:22Z -->"
    );
    assert_eq!(
        unclose("- [x] t <!-- id:a-1 done:2026-11-07 pr:1 --> #low", &stamp),
        "- [ ] t <!-- id:a-1 reopened:2026-12-02T11:20:22Z --> #low",
        "text after the marker stays, and the row is never dropped"
    );
    assert_eq!(
        unclose(
            "- [x] t <!-- id:a-1 reopened:2026-11-30T01:00:00Z done:2026-12-01 pr:2 -->",
            &stamp
        ),
        "- [ ] t <!-- id:a-1 reopened:2026-12-02T11:20:22Z -->",
        "a second reopen replaces the first one's stamp"
    );
}

// ar-5902: a version note holds copies of a row's id (the sprint snapshot under `## Committed`,
// an earlier close under `## Done rows`). `done <id>` reads the board's `## Tasks` only, so it
// closes the open `[/]` row there and leaves the note's copies as they were.
#[test]
fn done_closes_the_started_board_row_not_its_copy_in_a_version_note() {
    let root = std::env::temp_dir().join(format!("ptask-done-copy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(dir.join("agent/versions")).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(
            dir.join("agent/README.md"),
            "# demo - agent board\n\n## Tasks\n- [/] fix(a): started #size/s <!-- id:dm-1 run:1124 -->\n",
        )
        .unwrap();
    let note = "# demo v0.1.0\n\n## Committed\n<!-- window: opened=2026-11-18 due=- -->\n- fix(a): started, as committed #size/s <!-- id:dm-1 -->\n<!-- /window -->\n\n## Done rows\n- [x] fix(a): an earlier close #size/s <!-- id:dm-1 done:2026-11-20 pr:9 -->\n";
    fs::write(dir.join("agent/versions/v0.1.0.md"), note).unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);

    let pick = Pick::new("dm-1", false).unwrap();
    assert_eq!(
        done(
            &p,
            &log,
            "demo",
            &pick,
            None,
            Some("test"),
            None,
            Lane::Agent,
            None
        )
        .unwrap(),
        0
    );
    let board = fs::read_to_string(dir.join("agent/README.md")).unwrap();
    assert!(
        !board.contains("- [/]") && board.contains("- [x] fix(a): started"),
        "the started row closed: {board}"
    );
    assert!(
        board.contains("id:dm-1 done:") && board.contains("unverified: test"),
        "the close keeps the id and stamps its evidence: {board}"
    );
    assert_eq!(
        fs::read_to_string(dir.join("agent/versions/v0.1.0.md")).unwrap(),
        note,
        "the note's copies are history, never the row the close acts on"
    );
    // Negative control: with no open board row, the note's copies are all there is, and
    // `done` finds nothing to close.
    fs::write(
        dir.join("agent/README.md"),
        "# demo - agent board\n\n## Tasks\n",
    )
    .unwrap();
    assert_eq!(
        done(
            &p,
            &log,
            "demo",
            &pick,
            None,
            Some("test"),
            None,
            Lane::Agent,
            None
        )
        .unwrap(),
        1
    );
    assert_eq!(
        fs::read_to_string(dir.join("agent/versions/v0.1.0.md")).unwrap(),
        note
    );
    let _ = fs::remove_dir_all(&root);
}

// An id is never reused: the max is taken over both lanes and the archive, and a dropped
// row keeps its id on the sheet.
#[test]
fn next_id_is_one_past_the_highest_id_anywhere_in_the_project() {
    let dir = std::env::temp_dir().join(format!("ptask-ids-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("agent")).unwrap();
    fs::create_dir_all(dir.join("versions")).unwrap();
    assert_eq!(next_id(&dir, "ar"), "ar-1", "an empty project starts at 1");
    fs::write(dir.join("README.md"), "- [ ] a <!-- id:ar-3 -->\n").unwrap();
    fs::write(
        dir.join("agent/README.md"),
        "- [x] b <!-- id:ar-9 dropped: stale -->\n",
    )
    .unwrap();
    fs::write(
        dir.join("versions/v0.1.0.md"),
        "- [x] c <!-- id:ar-12 pr:4 -->\n",
    )
    .unwrap();
    fs::write(dir.join("notes.txt"), "id:ar-99 is not on a sheet\n").unwrap();
    fs::write(
        dir.join("other.md"),
        "- [ ] d <!-- id:bar-40 id:xar-41 -->\n",
    )
    .unwrap();
    assert_eq!(next_id(&dir, "ar"), "ar-13");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_drop_says_why_or_names_its_duplicate_never_both() {
    assert_eq!(drop_stamp(Some("stale"), None).unwrap(), "dropped: stale");
    assert_eq!(drop_stamp(None, Some("ar-142")).unwrap(), "dup:ar-142");
    assert!(drop_stamp(None, None).is_err(), "a drop with no reason");
    assert!(drop_stamp(Some("x"), Some("ar-1")).is_err(), "both");
    assert!(
        drop_stamp(None, Some("the other one")).is_err(),
        "--dup takes an id"
    );
    assert!(
        drop_stamp(Some("  "), None).is_err(),
        "a blank reason is no reason"
    );
}

#[test]
fn an_id_shaped_query_picks_that_row_and_no_other() {
    let pick = w("AR-14");
    assert!(matches!(pick, Pick::Id(ref id) if id == "ar-14"));
    assert!(pick.hits("- [ ] fix(a): b #high <!-- id:ar-14 -->"));
    assert!(pick.hits("- [/] fix(a): b #high <!-- id:ar-14 pr:3 -->"));
    assert!(
        !pick.hits("- [ ] fix(a): b #high <!-- id:ar-142 -->"),
        "a prefix"
    );
    assert!(
        !pick.hits("- [x] fix(a): b #high <!-- id:ar-14 -->"),
        "closed"
    );
    assert!(
        !pick.hits("- [ ] see ar-14 for the cause #high"),
        "text is not an id"
    );
    assert!(matches!(w("inotify"), Pick::Words(_)));
}

/// ar-5938: a moved row's queue item is re-pointed by `agent-queue rehome`, handed the id,
/// the board, the lane and the org; a bin that fails or is missing only warns.
#[test]
fn a_move_hands_the_row_id_and_its_new_board_to_agent_queue_rehome() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("rehome-bin-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let (bin, log) = (dir.join("fake-aq"), dir.join("args"));
    let script = format!(
        "#!/bin/sh\necho \"$*\" > {}\necho \"i-1: row x\"\n",
        log.display()
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    // Another test's fork can still hold the stub's write fd: the exec the asserts depend on
    // would fail with ETXTBSY, `rehome_items` would only warn, and `log` would never be written.
    crate::config::test_exec_ready(&bin, &[]);
    rehome_items(
        bin.to_str().unwrap(),
        "ar-9",
        "src",
        "trader",
        Some("work"),
        Lane::Agent,
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap().trim(),
        "rehome ar-9 --from src --board trader --lane agent --profile work"
    );
    fs::remove_file(&log).unwrap();
    rehome_items(
        bin.to_str().unwrap(),
        "ar-9",
        "src",
        "trader",
        None,
        Lane::Human,
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap().trim(),
        "rehome ar-9 --from src --board trader --lane human"
    );
    // A missing bin and a failing one warn and return: the move already landed.
    rehome_items(
        "/nonexistent/agent-queue",
        "ar-9",
        "src",
        "trader",
        None,
        Lane::Agent,
    );
    fs::write(&bin, "#!/bin/sh\nexit 3\n").unwrap();
    rehome_items(
        bin.to_str().unwrap(),
        "ar-9",
        "src",
        "trader",
        None,
        Lane::Agent,
    );
    let _ = fs::remove_dir_all(&dir);
}
