use super::*;

#[test]
fn weigh_reads_project_state_and_weight_from_a_git_grep_line() {
    let w = |l: &str| weigh(l).map(|w| (w.project, w.id, w.state, w.weight));
    let at = "abc123:personal/projects/current/agent-runtime/agent/README.md:";
    // A project dir named `agent`, and `/agent/` in the row text, leave the path split alone.
    assert_eq!(
            w("abc123:lab/projects/current/agent/agent/README.md:- [ ] fix: see x/agent/y <!-- id:ag-1 -->"),
            Some(("agent".into(), "ag-1".into(), "open", 1))
        );
    assert_eq!(
        w(&format!("{at}- [ ] fix(x): y #pts/5 <!-- id:ar-1 -->")),
        Some(("agent-runtime".into(), "ar-1".into(), "open", 5))
    );
    assert_eq!(
        w(&format!("{at}- [/] fix(x): y #size/s <!-- id:ar-2 -->")).map(|t| t.2),
        Some("open")
    );
    assert_eq!(
        w(&format!(
            "{at}- [x] fix(x): y #pts/3 <!-- id:ar-3 pr:12 -->"
        ))
        .map(|t| (t.2, t.3)),
        Some(("done", 3))
    );
    // Closed undelivered is dropped, never done: a cleanup is not burn.
    for m in ["dropped: 2026-11-24", "dup:ar-1"] {
        assert_eq!(
            w(&format!("{at}- [x] fix(x): y <!-- id:ar-4 {m} -->")).map(|t| (t.2, t.3)),
            Some(("dropped", 1))
        );
    }
    // No rev prefix (a working-tree grep) reads the same project.
    assert_eq!(
        w("bnb/projects/current/dodginballs/agent/README.md:- [ ] a <!-- id:db-9 -->").map(|t| t.0),
        Some("dodginballs".into())
    );
    // Not a task, no id, or not an agent sheet: nothing.
    assert_eq!(w(&format!("{at}## Tasks")), None);
    assert_eq!(w(&format!("{at}- [ ] no id")), None);
    assert_eq!(
        w("p/projects/current/x/README.md:- [ ] a <!-- id:xy-1 -->"),
        None
    );
    // A version note's rows have no checkbox and are closed: done, or dropped by marker.
    let v = "abc:personal/projects/current/agent-runtime/agent/versions/v0.2.0.md:";
    assert_eq!(
        w(&format!("{v}- fix(x): y #pts/8 <!-- id:ar-5 -->")).map(|t| (t.2, t.3)),
        Some(("done", 8))
    );
    assert_eq!(
        w(&format!(
            "{v}- fix(x): y <!-- id:ar-6 dropped: 2026-11-20 -->"
        ))
        .map(|t| t.2),
        Some("dropped")
    );
    assert_eq!(w(&format!("{v}## Done")), None);
}

#[test]
fn render_strips_the_checkbox_but_keeps_every_word() {
    assert_eq!(
        render("- [ ] agentctl roles (0d) <!-- since:2026-08-05 -->"),
        "agentctl roles"
    );
    assert_eq!(render("- [ ] plain one"), "plain one");
}

// A tag that routes nothing must not be rendered as though it did. Swallowing it would
// make a tagged row indistinguishable from an untagged one, which is how someone ends up
// waiting on an agent nothing ever told.
#[test]
fn a_stray_ai_tag_shows_as_the_raw_text_it_is() {
    assert_eq!(render("- [ ] agentctl roles #ai"), "agentctl roles #ai");
}

#[test]
fn each_board_reads_its_own_sheet() {
    let dir = sheet(
        "demo",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] human task\n- [ ] tagged but still mine #ai\n- [x] done one\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] agent subtask\n",
    );

    // The queue holds every open row on the human's sheet, tag or no tag. The lane no
    // longer filters, so the human board can no longer hide a row from its own list.
    let human = project_block("demo", &dir, Lane::Human).unwrap();
    assert!(human.contains("## demo · v0.3.0 — 2 open"), "{human}");
    assert!(human.contains("human task"), "{human}");
    assert!(human.contains("tagged but still mine"), "{human}");
    assert!(
        !human.contains("agent subtask"),
        "the agent sheet is a different file:\n{human}"
    );

    let agent = project_block("demo", &dir, Lane::Agent).unwrap();
    // The agent board lists its board rows under the tiers line.
    assert!(
        agent.contains("## demo · v0.3.0 — Today 1 | Release epics 0 | Epic backlog 0\n"),
        "{agent}"
    );
    assert!(agent.contains("- [ ] agent subtask"), "{agent}");
    assert!(!agent.contains("human task"), "{agent}");

    // the checked item counts for neither
    assert!(!human.contains("done one") && !agent.contains("done one"));

    let _ = std::fs::remove_dir_all(&dir);
}

// Every project is scaffolded with an agent sheet whose only row is the empty `- [ ] `
// placeholder. Rendering those would bury the working boards under sixteen empty stanzas.
#[test]
fn an_agent_sheet_holding_only_the_scaffold_placeholder_renders_nothing() {
    let dir = sheet(
        "idlebot",
        "# idlebot\nVersion: v0.1.0\n\n## Tasks\n- [ ] mine only\n",
    );
    write_agent_sheet(
        &dir,
        "# idlebot - agent board\nVersion: v0.1.0\n\n## Tasks\n- [ ] \n",
    );
    assert!(project_block("idlebot", &dir, Lane::Agent).is_none());
    assert!(project_rollup_line("idlebot", &dir, Lane::Agent).is_none());
    let h = project_block("idlebot", &dir, Lane::Human).unwrap();
    assert!(h.contains("mine only"), "{h}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_with_no_agent_dir_at_all_is_absent_not_an_error() {
    let dir = sheet(
        "bare",
        "# bare\nVersion: v0.1.0\n\n## Tasks\n- [ ] mine only\n",
    );
    assert!(project_block("bare", &dir, Lane::Agent).is_none());
    assert!(project_rollup_line("bare", &dir, Lane::Agent).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// Location is the lane now, so the `#aid` substring trap cannot exist on this path: a
// row on the agent sheet is an agent row whatever words it contains.
#[test]
fn a_row_is_classified_by_its_file_not_by_any_token_in_it() {
    let dir = sheet(
        "aidkit",
        "# aidkit\nVersion: v0.1.0\n\n## Tasks\n- [ ] restock #aid kit\n",
    );
    write_agent_sheet(
        &dir,
        "# aidkit - agent board\nVersion: v0.1.0\n\n## Tasks\n\
             - [ ] audit the #aid inventory\n",
    );
    let h = project_block("aidkit", &dir, Lane::Human).unwrap();
    assert!(h.contains("restock #aid kit"), "{h}");
    let a = project_block("aidkit", &dir, Lane::Agent).unwrap();
    assert!(a.contains("audit the #aid inventory"), "{a}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_list_still_renders_the_project() {
    let dir = std::env::temp_dir().join(format!("notes-board-e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A sheet whose only row is the scaffold placeholder is EMPTY, not one item.
    std::fs::write(
        dir.join("README.md"),
        "# quiet\nVersion: v0.1.0\n\n## Tasks\n- [ ] \n",
    )
    .unwrap();

    let b = project_block("quiet", &dir, Lane::Human).unwrap();
    // Dropping the project entirely would read as "not set up" rather than "idle".
    assert!(b.contains("## quiet · v0.1.0 — 0 open"), "{b}");
    assert!(b.contains("nothing queued"), "{b}");
    assert!(
        !b.contains("(0 @ai)"),
        "no lane count when there is none:\n{b}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Only a `#prio/focus` project's windows are sprints: its open window and the one queued
/// behind it show, and the Sprint total counts it. The same windows on a project that is not
/// focus stay on disk but show nowhere on the board.
#[test]
fn only_a_focus_project_shows_sprints() {
    let focus = "# demo\nVersion: v0.2.0 #alpha #prio/focus\nFocus until: 2099-01-01 00:00 +0000\n\n## Tasks\n";
    let dir = sheet("feed-sprints-focus", focus);
    // The shipped row today gives the lock its capacity ([`crate::window::capacity`]).
    let today = chrono::Local::now().date_naive();
    write_agent_sheet(
        &dir,
        &format!(
            "# demo - agent board\n\n## Tasks\n\
                 - [ ] fix(a): open one #size/s <!-- id:dm-1 -->\n\
                 - [ ] fix(a): next one #size/s #v0.2.1 <!-- id:dm-2 -->\n\
                 ### Done\n\
                 - [x] fix(z): shipped #size/xl <!-- id:dm-3 pr:9 done:{today} -->\n"
        ),
    );
    let now = today.and_hms_opt(12, 0, 0).unwrap();
    let ix = crate::epics::Index::of(&dir, Some((0, 2, 0)));
    crate::window::lock_sprint(&dir, "demo", (0, 2, 0), now, 240, &ix).unwrap();
    crate::window::queue_sprint(&dir, "demo", (0, 2, 0), None, now, 240).unwrap();
    let lines = |dir: &std::path::Path| {
        let (proj, rows) = feed_for_dir("bnb", "demo", dir, today);
        let t = Totals::of(&rows, std::slice::from_ref(&proj));
        let v: Vec<String> = sprint_lines(&[proj], (&rows, &[]), now)
            .into_iter()
            .map(|s| s.version)
            .collect();
        (v, t.sprint.committed)
    };
    let (v, committed) = lines(&dir);
    assert_eq!(
        v,
        ["v0.2.0", "v0.2.1"],
        "the open sprint, then the queued one"
    );
    assert!(committed > 0, "the Sprint total counts the focus window");
    // NEGATIVE CONTROL: the same windows, the project no longer focus.
    std::fs::write(dir.join("README.md"), focus.replace(" #prio/focus", "")).unwrap();
    assert_eq!(
        lines(&dir),
        (Vec::<String>::new(), 0),
        "not focus: no sprint"
    );
    // Its own tiers line keeps the window: the sweep still tiers its agent board by it.
    let (proj, _) = feed_for_dir("bnb", "demo", &dir, today);
    assert!(proj.tiers.starts_with("Sprint "), "{}", proj.tiers);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `sheet <name>` -> a temp project dir holding that README body.
pub(super) fn sheet(name: &str, body: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "notes-board-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("README.md"), body).unwrap();
    dir
}

const RELEASE_SHEET: &str = "# demo\nVersion: v1.13.0\n\n## Inbox\n- [ ] raw words\n\n## Tasks\n\
        - [ ] open now\n- [ ] open later #v1.14.0\n- [x] shipped now <!-- pr:7 -->\n  was: words\n\
        - [x] shipped early #v1.14.0 <!-- pr:8 -->\n- [x] old tag counts as now #v1.12.0\n";

#[test]
fn a_release_view_is_the_rows_the_release_would_gate_on_and_freeze() {
    let cur = Some((1, 13, 0));
    let (open, closed) = release_rows(RELEASE_SHEET, cur, (1, 13, 0));
    assert_eq!(open, vec!["- [ ] open now"]);
    assert_eq!(
        closed,
        vec![
            "- [x] shipped now <!-- pr:7 -->",
            "- [x] old tag counts as now #v1.12.0"
        ]
    );
    // A row aimed later is in ITS release, open or closed, and never in the open one.
    let (open, closed) = release_rows(RELEASE_SHEET, cur, (1, 14, 0));
    assert_eq!(open, vec!["- [ ] open later #v1.14.0"]);
    assert_eq!(closed, vec!["- [x] shipped early #v1.14.0 <!-- pr:8 -->"]);
    // NEGATIVE CONTROL: an inbox line is not on the board, and a release nothing is aimed
    // at is empty.
    let (open, closed) = release_rows(RELEASE_SHEET, cur, (2, 0, 0));
    assert!(open.is_empty() && closed.is_empty());
}

#[test]
fn an_id_lookup_finds_a_row_in_any_version_open_or_closed_and_names_its_dup() {
    let dir = sheet(
        "byid",
        "# demo\nVersion: v0.5.5\n\n## Tasks\n- [ ] fix(a): human row <!-- id:dm-9 -->\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.5.5\n\n## Tasks\n\
             - [ ] fix(a): now <!-- id:dm-1 -->\n\
             - [ ] fix(b): later #v0.5.6 <!-- id:dm-2 -->\n  goal: the later one\n\
             - [x] fix(c): folded <!-- id:dm-3 dup:dm-1 -->\n\
             - [x] fix(d): dropped <!-- id:dm-4 dropped: stale -->\n",
    );
    std::fs::create_dir_all(dir.join("agent/versions")).unwrap();
    std::fs::write(
        dir.join("agent/versions/v0.5.4.md"),
        "# demo v0.5.4\n\n## Done rows\n- [x] fix(e): rolled <!-- id:dm-5 dup:dm-2 -->\n",
    )
    .unwrap();
    let today = Local::now().date_naive();
    let ids: Vec<String> = ["dm-2", "dm-3", "dm-4", "dm-5"].map(String::from).to_vec();
    let rows = rows_by_id("bnb", "demo", &dir, today, &ids);
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.id.clone().unwrap(),
                r.state,
                r.lane,
                r.version.clone().unwrap(),
                r.dup.clone(),
            )
        })
        .collect();
    let dup = |s: &str| Some(s.to_string());
    assert_eq!(
        got,
        vec![
            ("dm-2".into(), "open", "agent", "v0.5.6".into(), None),
            ("dm-3".into(), "done", "agent", "v0.5.5".into(), dup("dm-1")),
            ("dm-4".into(), "done", "agent", "v0.5.5".into(), None),
            ("dm-5".into(), "done", "agent", "v0.5.4".into(), dup("dm-2")),
        ]
    );
    assert_eq!(rows[0].details, vec!["goal: the later one"]);
    assert!(rows[0].raw.ends_with("<!-- id:dm-2 -->"), "{}", rows[0].raw);
    // NEGATIVE CONTROL: an id that is not asked for, open on the board, is not printed.
    assert!(rows.iter().all(|r| r.id.as_deref() != Some("dm-1")));
    assert!(rows_by_id("bnb", "demo", &dir, today, &["dm-77".into()]).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_release_view_reads_both_lanes_and_the_frozen_notes() {
    let dir = sheet("relview", RELEASE_SHEET);
    write_agent_sheet(
            &dir,
            "# demo - agent board\n\n## Tasks\n- [ ] agent open\n- [x] agent stale <!-- dropped: superseded -->\n",
        );
    std::fs::create_dir_all(dir.join("versions")).unwrap();
    std::fs::write(
        dir.join("versions/v1.12.0.md"),
        "# demo\nVersion: v1.12.0\n\n## Tasks\n- [x] frozen row <!-- pr:3 -->\n",
    )
    .unwrap();

    let (open, closed) = release_view(&dir, (1, 13, 0));
    let open: Vec<String> = open.iter().map(|(l, r)| release_line(*l, r)).collect();
    let closed: Vec<String> = closed.iter().map(|(l, r)| release_line(*l, r)).collect();
    assert_eq!(open, vec!["- [ ] open now", "- [ ] agent open (agent)"]);
    assert_eq!(
        closed,
        vec![
            "- [x] shipped now (pr:7)",
            "- [x] old tag counts as now",
            "- [x] agent stale (agent) (dropped)"
        ]
    );
    // The agent note holds both lanes' rolled-off rows: each counts in its own lane.
    std::fs::create_dir_all(dir.join("agent/versions")).unwrap();
    std::fs::write(
        dir.join("agent/versions/v1.13.0.md"),
        "# n\n\n## Done rows\n- [x] agent rolled <!-- pr:5 -->\n\n\
             ## Sheet done rows\n- [x] human rolled <!-- pr:6 -->\n",
    )
    .unwrap();
    let (_, closed) = release_view(&dir, (1, 13, 0));
    let closed: Vec<String> = closed.iter().map(|(l, r)| release_line(*l, r)).collect();
    assert!(
        closed.contains(&"- [x] human rolled (pr:6)".to_string()),
        "{closed:?}"
    );
    assert!(
        closed.contains(&"- [x] agent rolled (agent) (pr:5)".to_string()),
        "{closed:?}"
    );
    assert!(
        !closed.iter().any(|l| l.contains("human rolled (agent)")),
        "{closed:?}"
    );
    // A frozen release is read from its note: the live sheet holds none of it.
    let (open, closed) = release_view(&dir, (1, 12, 0));
    assert!(open.is_empty());
    let closed: Vec<String> = closed.iter().map(|(l, r)| release_line(*l, r)).collect();
    assert_eq!(closed, vec!["- [x] frozen row (pr:3)"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_version_feed_row_carries_its_state_priority_and_prs() {
    let row = VersionRow::of;
    let r = row("- [x] feat(a): shipped #high <!-- id:ar-1 pr:o/r#7 -->");
    assert_eq!(
        (r.id.as_deref(), r.state, r.priority, r.prs.clone()),
        (Some("ar-1"), "done", "high", vec!["o/r#7".to_string()])
    );
    assert_eq!(r.text, "feat(a): shipped");
    assert_eq!(row("- [/] doing it").state, "doing");
    // Negative control: a closed row closed undelivered is dropped, never done.
    assert_eq!(
        row("- [x] gone <!-- dropped: superseded -->").state,
        "dropped"
    );
    assert_eq!(row("- [ ] todo").state, "open");
}

#[test]
fn a_version_feed_project_has_its_rows_and_window_days_and_none_with_no_row() {
    let dir = sheet("relfeed", RELEASE_SHEET);
    std::fs::create_dir_all(dir.join("sprints")).unwrap();
    std::fs::write(
        dir.join("sprints/v1.13.0.md"),
        "# n\n\n## Committed\n<!-- window: opened=2026-11-18 due=2026-11-19 -->\n- open now\n",
    )
    .unwrap();
    let p = VersionProject::of("demo", &dir, (1, 13, 0)).unwrap();
    assert_eq!(
        (p.opened.as_deref(), p.due.as_deref()),
        (Some("2026-11-18"), Some("2026-11-19"))
    );
    let states: Vec<&str> = p.rows.iter().map(|r| r.state).collect();
    assert_eq!(states, vec!["open", "done", "done"]);
    // Negative control: a release nothing is aimed at lists no project.
    assert!(VersionProject::of("demo", &dir, (2, 0, 0)).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Give a fixture project the agents' half, at the one path `Lane::Agent` resolves.
pub(super) fn write_agent_sheet(dir: &std::path::Path, body: &str) {
    let agent = dir.join("agent");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::write(agent.join("README.md"), body).unwrap();
}

#[test]
fn agent_rows_emit_project_tab_text_from_the_agent_sheet_only() {
    let dir = sheet(
        "airows",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] human task\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] agent task\n- [x] done one\n",
    );
    let rows = agent_rows_for_dir("demo", &dir);
    // Exactly the agent sheet's open rows: not the human's, not the checked one.
    assert_eq!(rows, vec!["demo\tagent task".to_string()], "{rows:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// `session-preflight.sh` splits this positionally on the tab. Two fields, no prefix: a
// third column or a marker breaks turn-1 injection inside a hook that cannot report it.
#[test]
fn the_preflight_wire_format_is_two_tab_separated_fields() {
    let dir = sheet("wire", "# d\nVersion: v1\n\n## Tasks\n- [ ] only mine\n");
    write_agent_sheet(
        &dir,
        "# d - agent board\nVersion: v1\n\n## Tasks\n\
             - [ ] a thing #high <!-- pr:1218 -->\n",
    );
    let rows = agent_rows_for_dir("d", &dir);
    assert_eq!(rows, vec!["d\ta thing".to_string()]);
    assert_eq!(rows[0].split('\t').count(), 2, "{rows:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// done_old is the sweep's own roll-off rule read without a write: a row closed inside the
// window stays, one closed past it, or with no `done:` date, counts on either sheet.
#[test]
fn the_feed_counts_the_done_rows_the_next_sweep_rolls_off() {
    let now = chrono::Local::now().date_naive().format("%Y-%m-%d");
    let dir = sheet(
            "feed-done-old",
            &format!(
                "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] open one\n\n### Done\n\
                 - [x] closed today <!-- done:{now} -->\n- [x] closed long ago <!-- done:2020-01-01 -->\n"
            ),
        );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n- [x] undated close\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, _) = feed_for_dir("bnb", "demo", &dir, today);
    assert_eq!(
        proj.done_old, 2,
        "the 2020 row and the undated one, not today's"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The strip's epic pair: open feature epics on the human sheet, aimed at a release (any
// `#v`, the open one or a later one) or not. A standing epic, a closed one, a leaf and an
// epic on the agent sheet are not counted.
#[test]
fn the_feed_counts_feature_epics_aimed_and_untagged() {
    let dir = sheet(
        "feed-epics",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\n### Epics\n\
             - [ ] epic(saves): cloud saves #v0.3.0 <!-- id:dm-1 -->\n\
             - [/] epic(menus): new menus #v0.4.0 <!-- id:dm-2 -->\n\
             - [ ] epic(audio): spatial audio <!-- id:dm-3 -->\n\
             - [ ] epic(ui): ui to standard <!-- id:dm-4 -->\n\
             - [x] epic(net): netcode #v0.3.0 <!-- id:dm-5 -->\n\n\
             ### Next up\n- [ ] feat(saves): sync #of/dm-1 <!-- id:dm-6 -->\n",
    );
    write_agent_sheet(
            &dir,
            "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] epic(fleet): agent epic <!-- id:dm-7 -->\n- [ ] fix(fleet): a row <!-- id:dm-8 -->\n",
        );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    assert_eq!((proj.epic_open, proj.epic_backlog), (2, 1));
    let two = [proj, feed_for_dir("bnb", "demo", &dir, today).0];
    let t = Totals::of(&rows, &two);
    assert_eq!(
        (t.epic_open, t.epic_backlog),
        (4, 2),
        "every project's, summed"
    );
    // NEGATIVE CONTROL: at HEAD the open epics counted as rows on the board.
    assert_eq!(
        (t.open, t.human, t.agent),
        (2, 1, 1),
        "the board counts tasks: dm-6 and dm-8, never an epic"
    );
    assert_eq!(
        counts(&[], Lane::Agent, "demo", &dir),
        "Today 1 | Release epics 2 | Epic backlog 1",
        "the agent lane reads its feed entry, not the rows passed in; the agent epic is no row on it"
    );
    // Negative control: no human sheet, no epics.
    let bare = sheet("feed-epics-bare", "");
    std::fs::remove_file(bare.join("README.md")).unwrap();
    assert_eq!(crate::epics::strip_counts(&bare), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}

// A row held to a future `#at/` date is open work from its date, on any lane: the feed lists it
// (the Held chip) and no total counts it, `open` and `human` included.
#[test]
fn totals_leave_out_a_row_held_to_a_future_date() {
    let dir = sheet(
        "feed-held",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
         - [ ] fix(ui): a human row #at/2026-11-20/0900 <!-- id:dm-1 -->\n\
         - [ ] fix(ui): a human row ready #at/2026-11-03/0900 <!-- id:dm-2 -->\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
         - [ ] fix(ui): an agent row #at/2026-11-20/0900 <!-- id:dm-3 -->\n\
         - [/] fix(ui): started early #at/2026-11-20/0900 <!-- id:dm-4 -->\n\
         - [ ] fix(ui): an agent row ready <!-- id:dm-5 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let held: Vec<_> = rows
        .iter()
        .filter(|r| r.held())
        .filter_map(|r| r.id.as_deref())
        .collect();
    assert_eq!(
        held,
        ["dm-1", "dm-3"],
        "open and ahead; a started row is never held"
    );
    let t = Totals::of(&rows, std::slice::from_ref(&proj));
    assert_eq!(
        (t.open, t.human, t.agent, t.doing),
        (3, 1, 2, 1),
        "dm-2, dm-4 and dm-5: neither held row counts"
    );
    // Negative control: the date reached, the row counts again (the gate is read, never stored).
    let later = chrono::NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, later);
    assert!(rows.iter().all(|r| !r.held()));
    let t = Totals::of(&rows, std::slice::from_ref(&proj));
    assert_eq!(
        (t.open, t.human),
        (5, 2),
        "every row counts once its date is here"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The feed is what both board UIs read: every lane, each row parsed into the shared fields,
// and `raw` exactly the line so `ptask --exact` can find it again.
#[test]
fn the_feed_reads_all_three_lanes_into_one_row_shape() {
    let dir = sheet(
        "feed",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] ship it #urgent #c1102 #v0.3.0 #due1110\n- [/] in flight\n- [x] closed\n\n\
             - [ ] later one #v0.4.0\n",
    );
    write_agent_sheet(
            &dir,
            "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(fleet): break it down #low #tier/2 #requested #worker/requested #keep #size/m \
             <!-- id:dm-7 ask:Ab12 -->\n",
        );
    std::fs::write(
        crate::playtest::path(&dir),
        "# Playtest\n\n## Arena\n- [ ] spawn 4 bots <!-- pr:812 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    assert_eq!(
        (proj.open, proj.agent_open, proj.playtest_open),
        (2, 1, 1),
        "the later row and the closed row are not on the board"
    );
    assert_eq!(proj.version.as_deref(), Some("v0.3.0"));
    let mut with_focus = rows.clone();
    with_focus.push(FeedRow {
        lane: "focus",
        ..rows[0].clone()
    });
    assert_eq!(
        Totals::of(&with_focus, std::slice::from_ref(&proj)),
        Totals {
            open: 4,
            doing: 1,
            queued: 1,
            human: 2,
            agent: 1,
            playtest: 1,
            ..Default::default()
        },
        "the board's count: every open row of the three sheets, never a Focus or closed row"
    );
    let lanes: Vec<&str> = rows.iter().map(|r| r.lane).collect();
    assert_eq!(lanes, ["human", "human", "agent", "playtest"]);
    let open_agent: Vec<Option<&str>> = rows
        .iter()
        .filter(|r| r.lane == "agent" && r.state == "open")
        .map(|r| r.section)
        .collect();
    assert_eq!(
        open_agent,
        [Some("board")],
        "every open agent row is under Board, as on the swept sheet"
    );

    let r = &rows[0];
    assert_eq!(r.text, "ship it");
    assert_eq!((r.state, r.priority), ("open", "urgent"));
    assert_eq!(
        r.tags,
        ["due1110"],
        "priority, version and created have their own fields"
    );
    assert_eq!(r.since.as_deref(), Some("2026-11-02"));
    assert_eq!(r.version.as_deref(), Some("v0.3.0"));
    assert_eq!((r.tier, r.requested), (None, false));
    assert_eq!(r.raw, "- [ ] ship it #urgent #c1102 #v0.3.0 #due1110");
    assert_eq!(r.line, 5);

    let r = &rows[1];
    assert_eq!(
        (r.state, r.priority),
        ("doing", "normal"),
        "untagged means normal"
    );

    let r = &rows[2];
    assert_eq!(
        (r.priority, r.tags.clone()),
        ("low", vec!["keep".to_string()]),
        "tier, requested, worker and size have their own fields"
    );
    assert_eq!(
        (r.id.as_deref(), r.r#type.as_deref(), r.area.as_deref()),
        (Some("dm-7"), Some("fix"), Some("fleet"))
    );
    assert_eq!(r.size.as_deref(), Some("m"));
    assert_eq!((r.tier, r.requested), (Some(2), true));
    assert_eq!(r.worker.as_deref(), Some("requested"));
    assert_eq!(r.project.as_deref(), Some("demo"));
    assert_eq!(r.marker.as_deref(), Some("id:dm-7 ask:Ab12"));
    assert!(r.sheet.ends_with("agent/README.md"), "{}", r.sheet);

    let r = &rows[3];
    assert_eq!(
        (r.version.clone(), r.game.as_deref()),
        (None, Some("Arena"))
    );
    assert_eq!(r.marker.as_deref(), Some("pr:812"));
    assert_eq!(r.text, "spawn 4 bots");

    // The serialized names are the contract the UIs read.
    let v = serde_json::to_value(&rows[0]).unwrap();
    for k in [
        "profile",
        "project",
        "lane",
        "version",
        "game",
        "state",
        "priority",
        "tier",
        "worker",
        "requested",
        "id",
        "type",
        "area",
        "size",
        "points",
        "text",
        "tags",
        "tags_cased",
        "marker",
        "since",
        "filed",
        "sheet",
        "line",
        "raw",
        "automation",
        "untriaged",
        "section",
        "rank",
        "due",
        "parent",
        "weight",
        "closed",
        "prs",
    ] {
        assert!(v.get(k).is_some(), "missing {k}: {v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// The dispatch-relevant tags are fields, not strings a UI greps out of `tags`: the row's own
// target release, `#plan` as the mode, `#go` and an `#ask/` gate (plan phase 1).
#[test]
fn a_row_carries_its_target_mode_go_and_ask_gate_as_fields() {
    let sheet = std::path::Path::new("agent/README.md");
    let row = |line: &str| {
        let o = Origin {
            profile: "p",
            project: Some("demo"),
            lane: "agent",
            version: Some("v0.3.0"),
            game: None,
            sheet,
            sheet_row: true,
            aim: None,
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        feed_row(&o, (1, line), Vec::new(), today)
    };
    let r = row("- [ ] fix(x): a #high #plan #go #v0.4.0 #ask/Ab12/yes <!-- id:dm-1 -->");
    assert_eq!(
        (r.target.as_deref(), r.mode, r.go, r.ask),
        (Some("v0.4.0"), Some("plan"), true, true)
    );
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["target"], "v0.4.0");
    assert_eq!(
        (&v["mode"], &v["go"], &v["ask"]),
        (&"plan".into(), &true.into(), &true.into())
    );
    // Negative control: a plain row has none of them, and says so as null/false.
    let r = row("- [ ] fix(x): b #high <!-- id:dm-2 -->");
    assert_eq!((r.target, r.mode, r.go, r.ask), (None, None, false, false));
    // `#planet` and `#askew` are other words, not the tags.
    let r = row("- [ ] fix(x): c #planet #askew/1 #gone <!-- id:dm-3 -->");
    assert_eq!((r.mode, r.go, r.ask), (None, false, false));
}

// The feed says where the sweep lays each row out and in what order, so a view groups and
// sorts by `section` and `rank` instead of deriving its own (plan phase 2).
#[test]
fn each_row_carries_its_sheet_section_rank_due_and_parent() {
    let dir = sheet(
        "feedsections",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] epic(look): the look #high <!-- id:dm-1 -->\n\
             - [/] running #high <!-- id:dm-2 run:1109 -->\n\
             - [/] queued #low <!-- id:dm-3 -->\n\
             - [ ] child #urgent #of/dm-1 #due1110 #size/m <!-- id:dm-4 -->\n\
             - [ ] plain #low <!-- id:dm-5 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let got: Vec<(Option<&str>, Option<&str>)> =
        rows.iter().map(|r| (r.id.as_deref(), r.section)).collect();
    assert_eq!(
        got,
        [
            (Some("dm-1"), Some("epics")),
            (Some("dm-2"), Some("now")),
            (Some("dm-3"), Some("next")),
            (Some("dm-4"), Some("backlog")),
            (Some("dm-5"), Some("backlog")),
        ]
    );
    let child = &rows[3];
    assert_eq!(child.due.as_deref(), Some("2026-11-10"));
    assert_eq!(child.parent.as_deref(), Some("dm-1"));
    assert_eq!(child.weight, 3);
    assert!(
        child.rank < rows[4].rank,
        "due tomorrow and #urgent rank ahead of a plain #low"
    );
    assert_eq!(child.rank, crate::rank::of(&child.raw, today).key());
    let _ = std::fs::remove_dir_all(&dir);
}

// `notes doctor` flags a board with more than 5 urgent rows, or any urgent row older than 3
// days by its created tag; the same board with fewer, newer rows (or only non-urgent old
// ones) is clear, so the check is not just "always warn".
#[test]
fn urgent_findings_flag_a_pile_or_an_aged_row_per_board() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
    let rows = |project: &str, lines: &[&str]| -> Vec<FeedRow> {
        let o = Origin {
            profile: "p",
            project: Some(project),
            lane: "agent",
            version: Some("v1"),
            game: None,
            sheet: std::path::Path::new("x.md"),
            sheet_row: true,
            aim: None,
        };
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| feed_row(&o, (i + 1, l), Vec::new(), today))
            .collect()
    };
    let fresh = "- [ ] fix(a): hot #urgent #c1125";
    let mut all = rows("pile", &[fresh; 6]);
    all.extend(rows("ok", &[fresh; 5]));
    all.extend(rows(
        "aged",
        &[
            "- [ ] fix(a): old #urgent #c1122",
            fresh,
            "- [ ] fix(a): old but high #high #c1101",
        ],
    ));
    all.extend(rows("edge", &["- [ ] fix(a): three days #urgent #c1123"]));
    // An epic reads as its most urgent child, and a `since:` marker ages a row with no
    // created tag: the epic is not counted, the marker row is.
    all.extend(rows(
        "epic",
        &[
            "- [ ] epic(a): the epic #of/x #c1001 <!-- id:e-1 -->",
            "- [ ] fix(a): marked #urgent <!-- since:2026-11-01 -->",
        ],
    ));
    assert_eq!(
        urgent_findings(&all, today, 5, 3),
        [
            "aged 2 urgent (1 older than 3d)",
            "epic 1 urgent (1 older than 3d)",
            "pile 6 urgent (0 older than 3d)"
        ]
    );
}

// An epic ranks and shows as its most urgent open row, read across both lanes, whatever tag
// it carries; a closed or dropped row and a child epic do not count, and an epic with no open
// row is `empty`, ranked as `#low`. No epic is untriaged, so triage never tags one.
#[test]
fn an_epic_ranks_as_its_most_urgent_open_row() {
    let dir = sheet(
        "feedepicrank",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] epic(a): hot one #low <!-- id:dm-1 -->\n\
             - [ ] epic(b): calm one <!-- id:dm-2 -->\n\
             - [ ] epic(c): nothing open <!-- id:dm-3 -->\n\
             - [ ] epic(d): under an epic only #of/dm-3 <!-- id:dm-4 -->\n\
             - [x] feat(c): closed one #urgent #of/dm-3 <!-- id:dm-5 done:2026-11-08 pr:1 -->\n\
             - [x] feat(c): dropped one #urgent #of/dm-3 <!-- id:dm-6 dropped: stale -->\n",
    );
    let agent = crate::projects::agent_dir(&dir);
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::write(
        agent.join("README.md"),
        "# demo agent\n\n## Tasks\n\
             - [ ] fix(a): the fault #urgent #of/dm-1 <!-- id:dm-7 -->\n\
             - [ ] chore(a): tidy #low #of/dm-1 <!-- id:dm-8 -->\n\
             - [/] chore(b): sweep #low #of/dm-2 <!-- id:dm-9 -->\n\
             - [ ] chore(b): untagged #of/dm-2 <!-- id:dm-10 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let row = |id: &str| rows.iter().find(|r| r.id.as_deref() == Some(id)).unwrap();
    let got: Vec<(&str, bool)> = ["dm-1", "dm-2", "dm-3"]
        .iter()
        .map(|id| (row(id).priority, row(id).untriaged))
        .collect();
    assert_eq!(
        got,
        [("urgent", false), ("normal", false), ("empty", false)]
    );
    assert!(row("dm-1").rank < row("dm-2").rank, "urgent child first");
    assert!(row("dm-2").rank < row("dm-3").rank, "empty sinks");
    let low = row("dm-8");
    assert_eq!(
        row("dm-3").rank / 1_000_000,
        low.rank / 1_000_000,
        "empty ranks as #low"
    );
    // NEGATIVE CONTROL: a leaf keeps its own tag's word and rank.
    assert_eq!((low.priority, low.untriaged), ("low", false));
    assert_eq!(low.rank, crate::rank::of(&low.raw, today).key());
    assert!(row("dm-10").untriaged);
    let _ = std::fs::remove_dir_all(&dir);
}

// A row aimed at the head's `Target:` version, here on the agent board under a human-sheet
// epic, carries the target day in `release_due` and ranks as due on it; `due` stays its own.
#[test]
fn a_row_aimed_at_the_target_ranks_by_the_target_day() {
    let dir = sheet(
        "feedaim",
        "# demo\nVersion: v0.3.0\nTarget: v0.3.0 2026-11-10\n\n## Tasks\n\
             - [ ] epic(app): ship #v0.3.0 <!-- id:dm-1 -->\n",
    );
    let agent = crate::projects::agent_dir(&dir);
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::write(
        agent.join("README.md"),
        "# demo agent\n\n## Tasks\n- [ ] plain #low #c1001 <!-- id:dm-2 -->\n\
             - [ ] aimed #low #c1002 #of/dm-1 <!-- id:dm-3 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let row = |id: &str| rows.iter().find(|r| r.id.as_deref() == Some(id)).unwrap();
    let (plain, aimed) = (row("dm-2"), row("dm-3"));
    assert_eq!(aimed.release_due.as_deref(), Some("2026-11-10"));
    assert_eq!(aimed.due, None);
    assert_eq!(plain.release_due, None);
    assert!(aimed.rank < plain.rank, "{} vs {}", aimed.rank, plain.rank);
    // The feed's rank is the sweep's ordering rank, aim included, not the own-tags rank
    // pinning reads.
    let aim = crate::rank::Aim::of(&dir);
    assert_eq!(
        aimed.rank,
        crate::rank::aimed(&aimed.raw, today, aim.as_ref()).key()
    );
    assert_ne!(aimed.rank, crate::rank::of(&aimed.raw, today).key());
    let _ = std::fs::remove_dir_all(&dir);
}

// Done lists finished work, newest first: the sheets' `### Done` by default, and with a
// window the rows rolled into `agent/versions/` too. A dropped row is not finished work.
#[test]
fn done_reads_the_sheets_and_with_a_window_the_rolled_rows() {
    let dir = sheet(
        "feeddone",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] open\n\n---\n### Done\n\
             - [x] shipped <!-- id:dm-1 done:2026-11-08 pr:63 -->\n\
             - [x] gone <!-- id:dm-2 done:2026-11-08 dropped: no -->\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\n\n## Tasks\n- [ ] \n\n---\n### Done\n\
             - [x] agent fix <!-- id:dm-3 done:2026-11-09 pr:70 -->\n\
             - [x] aimed at a queued sprint #v0.3.1 <!-- id:dm-7 done:2026-11-09 pr:71 -->\n",
    );
    std::fs::create_dir_all(dir.join("agent/versions")).unwrap();
    std::fs::write(
        dir.join("agent/versions/v0.3.0.md"),
        "# v0.3.0\n\n## Done rows\n\
             - [x] rolled #of/dm-9 <!-- id:dm-4 done:2026-11-01 pr:50 -->\n\
             - [x] ancient #of/dm-9 <!-- id:dm-5 done:2026-09-01 pr:9 -->\n\n\
             ## Sheet done rows\n- [x] human rolled <!-- id:dm-6 done:2026-11-02 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let ids = |rows: Vec<FeedRow>| -> Vec<(String, &'static str)> {
        rows.into_iter()
            .map(|r| (r.id.unwrap_or_default(), r.lane))
            .collect()
    };
    let sheet_only = done_for_dir("bnb", "demo", &dir, today, Closed::Sheet);
    assert_eq!(sheet_only[0].section, Some("done"));
    assert_eq!(sheet_only[0].state, "done");
    assert_eq!(sheet_only[0].prs, ["70"]);
    assert_eq!(sheet_only[1].version.as_deref(), Some("v0.3.1"));
    // dm-7 is aimed past the open version and still closed: a gate on it must see it.
    assert_eq!(
        ids(sheet_only),
        [
            ("dm-3".into(), "agent"),
            ("dm-7".into(), "agent"),
            ("dm-1".into(), "human")
        ]
    );
    assert_eq!(
        ids(done_for_dir("bnb", "demo", &dir, today, Closed::Last(14))),
        [
            ("dm-3".into(), "agent"),
            ("dm-7".into(), "agent"),
            ("dm-1".into(), "human"),
            ("dm-6".into(), "human"),
            ("dm-4".into(), "agent"),
        ],
        "the window reads the rolled rows and leaves the ancient one out"
    );
    // `Rolled` is what a count of an epic's closed rows reads: the ancient row too, no window.
    let all = done_for_dir("bnb", "demo", &dir, today, Closed::Rolled);
    assert_eq!(all.len(), 3, "every rolled row, no sheet row");
    assert_eq!(
        all.iter()
            .filter(|r| r.tags.iter().any(|t| t == "of/dm-9"))
            .count(),
        2,
        "the rolled row and the ancient one both count under their epic"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// A row's details are the indented lines under it, read by the sheet parser, so a reader of
// the feed never re-parses the sheet; a row with nothing under it carries none.
#[test]
fn the_feed_carries_each_rows_details() {
    let dir = sheet("feeddetails", "# demo\n\n## Tasks\n- [ ] bare\n");
    write_agent_sheet(
        &dir,
        "# demo - agent board\n\n## Tasks\n\
             - [ ] planned one <!-- id:dm-1 -->\n  goal: it works\n  check: a test\n\
             - [ ] bare one <!-- id:dm-2 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let got: Vec<(&str, Vec<String>)> = rows
        .iter()
        .map(|r| (r.text.as_str(), r.details.clone()))
        .collect();
    assert_eq!(
        got,
        [
            ("bare", vec![]),
            (
                "planned one",
                vec!["goal: it works".to_string(), "check: a test".to_string()]
            ),
            ("bare one", vec![]),
        ]
    );
    let v = serde_json::to_value(&rows[1]).unwrap();
    assert_eq!(v["details"][0], "goal: it works");
    let _ = std::fs::remove_dir_all(&dir);
}

// Focus rows ride the same shape with no project; only the Focus section is read, so a
// task elsewhere in the note (a Log checklist) is not on the board.
#[test]
fn focus_rows_are_the_open_focus_tasks_with_no_project() {
    let dir = sheet("focus", "unused\n");
    let note = dir.join("2026-11-04.md");
    std::fs::write(
        &note,
        "# 2026-11-04\n\n## Focus\n- [ ] board ui #urgent\n- [x] done one\n- [/] going\n\n\
             ## Log\n- [ ] not focus\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let rows = focus_rows("personal", &note, today);
    let got: Vec<(&str, &str, Option<&str>, usize)> = rows
        .iter()
        .map(|r| (r.lane, r.text.as_str(), r.project.as_deref(), r.line))
        .collect();
    assert_eq!(
        got,
        [("focus", "board ui", None, 4), ("focus", "going", None, 6)]
    );
    assert_eq!(rows[0].priority, "urgent");
    assert!(focus_rows("personal", &dir.join("absent.md"), today).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_with_no_sheet_is_still_in_the_feed_with_no_rows() {
    let dir = sheet("feedbare", "# prose only\n");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("personal", "bare", &dir, today);
    assert!(rows.is_empty());
    assert_eq!((proj.version, proj.open), (None, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_rows_are_empty_for_a_project_with_no_agent_work() {
    // Empty is a valid answer, and must be empty rather than absent-or-error: the
    // preflight prints nothing and moves on.
    let dir = sheet("quiet", "# d\nVersion: v1\n\n## Tasks\n- [ ] only mine\n");
    assert!(agent_rows_for_dir("d", &dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_rows_are_empty_for_a_dir_with_no_sheet_at_all() {
    let dir = sheet("nosheet", "# prose only\n");
    std::fs::remove_file(dir.join("README.md")).unwrap();
    std::fs::write(dir.join("summary.md"), "# prose only, no tasks\n").unwrap();
    assert!(agent_rows_for_dir("d", &dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dir_with_no_sheet_is_skipped_not_rendered_empty() {
    let dir = std::env::temp_dir().join(format!("notes-board-n-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("summary.md"), "# prose only, no tasks\n").unwrap();
    assert!(project_block("nosheet", &dir, Lane::Human).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// --- layout: order, fold, links, case ------------------------------------------------

#[test]
fn listed_profiles_lead_and_the_rest_still_follow() {
    let layout = config::BoardLayout {
        order: vec!["biz".into(), "personal".into()],
        full: vec![],
    };
    let got = layout.sort(vec![
        "biz".to_string(),
        "acmecorp".to_string(),
        "personal".to_string(),
    ]);
    assert_eq!(got, vec!["biz", "personal", "acmecorp"]);
}

#[test]
fn an_unlisted_profile_is_never_dropped() {
    // The whole reason `order` appends rather than filters: an org missing from a
    // hand-edited config must still show its work, or the board silently loses a job.
    let layout = config::BoardLayout {
        order: vec!["biz".into()],
        full: vec![],
    };
    assert_eq!(
        layout.sort(vec![
            "aaa".to_string(),
            "biz".to_string(),
            "zzz".to_string()
        ]),
        vec!["biz", "aaa", "zzz"]
    );
}

#[test]
fn a_name_in_order_that_is_not_a_profile_is_ignored_not_fatal() {
    let layout = config::BoardLayout {
        order: vec!["typo".into(), "biz".into()],
        full: vec![],
    };
    assert_eq!(layout.sort(vec!["biz".to_string()]), vec!["biz"]);
}

#[test]
fn an_empty_full_list_means_every_profile_renders_full() {
    // Opt-in: a machine that never writes `[board_layout]` must see the old board.
    let layout = config::BoardLayout::default();
    assert!(layout.is_full("personal"));
    assert!(layout.is_full("anything"));
}

#[test]
fn naming_one_profile_full_folds_the_others() {
    let layout = config::BoardLayout {
        order: vec![],
        full: vec!["biz".into()],
    };
    assert!(layout.is_full("biz"));
    assert!(!layout.is_full("personal"));
}

#[test]
fn a_rollup_line_is_one_line_with_the_counts_and_the_agent_lane_next() {
    let dir = sheet(
        "folded",
        "# folded\nVersion: v0.0.1\n\n## Tasks\n\
             - [ ] a human item\n- [x] shipped\n",
    );
    write_agent_sheet(
        &dir,
        "# folded - agent board\nVersion: v0.0.1\n\n## Tasks\n\
             - [ ] push nightly-sync dedup fix\n",
    );
    let l = project_rollup_line("folded", &dir, Lane::Human).unwrap();

    assert_eq!(l.lines().count(), 1, "a rollup must stay one line:\n{l}");
    assert!(!l.contains("- [ ]"), "no checkboxes in a rollup:\n{l}");
    assert!(l.contains("v0.0.1 - 1 open"), "{l}");
    assert!(l.contains("next: a human item"), "{l}");
    assert!(
        !l.contains("nightly-sync"),
        "the agent sheet is a different file:\n{l}"
    );

    // and the same project on the agent board shows what it left in flight
    let a = project_rollup_line("folded", &dir, Lane::Agent).unwrap();
    assert!(
        a.contains("v0.0.1 - Today 1 | Release epics 0 | Epic backlog 0"),
        "{a}"
    );
    assert!(
        a.contains("next: push nightly-sync dedup fix"),
        "next is a board row:\n{a}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_playtest_checks_are_one_counted_line_on_the_human_board_only() {
    let dir = sheet(
        "playtest",
        "# game\nVersion: v0.1.0\n\n## Tasks\n- [ ] a sheet row\n",
    );
    std::fs::write(
        crate::playtest::path(&dir),
        "# Playtest\n\n## General\n- [ ] lobby: two pads join\n- [x] title: fades\n\n\
             ## Dodgeball\n- [ ] arena: ball never clips\n- [ ] menu: back exits\n",
    )
    .unwrap();

    let vault = dir.parent().unwrap();
    let name = dir.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        playtest_line_for(&dir, vault).unwrap(),
        format!("- 3 playtest checks waiting -> [[{name}/playtest|playtest.md]]\n")
    );

    let b = project_block("game", &dir, Lane::Human).unwrap();
    assert_eq!(b.matches("playtest check").count(), 1, "{b}");
    assert!(b.contains("3 playtest checks waiting -> "), "{b}");
    assert!(
        !b.contains("lobby") && !b.contains("arena"),
        "never the rows:\n{b}"
    );
    let r = project_rollup_line("game", &dir, Lane::Human).unwrap();
    assert!(r.contains("\n  - 3 playtest checks waiting -> "), "{r}");
    write_agent_sheet(
        &dir,
        "# game - agent board\nVersion: v0.1.0\n\n## Tasks\n- [ ] sub\n",
    );
    let a = project_block("game", &dir, Lane::Agent).unwrap();
    assert!(!a.contains("playtest"), "{a}");

    // every check ticked: no line at all
    std::fs::write(
        crate::playtest::path(&dir),
        "# Playtest\n\n## General\n- [x] done\n",
    )
    .unwrap();
    assert!(playtest_line_for(&dir, vault).is_none());
    assert!(!project_block("game", &dir, Lane::Human)
        .unwrap()
        .contains("playtest"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rollup_falls_back_to_the_human_lane_when_there_is_no_agent_row() {
    let dir = sheet(
        "humanonly",
        "# humanonly\nVersion: v1.0.0\n\n## Tasks\n- [ ] only mine\n",
    );
    let l = project_rollup_line("humanonly", &dir, Lane::Human).unwrap();
    assert!(l.contains("next: only mine"), "{l}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_list_rolls_up_without_a_next() {
    let dir = sheet("idle", "# idle\nVersion: v0.1.0\n\n## Tasks\n");
    let l = project_rollup_line("idle", &dir, Lane::Human).unwrap();
    assert!(l.contains("0 open"), "{l}");
    assert!(!l.contains("next:"), "nothing to point at:\n{l}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rollup_needs_a_sheet_like_a_block_does() {
    let dir = sheet("notasks", "# prose\n");
    assert!(project_rollup_line("notasks", &dir, Lane::Human).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_long_next_truncates_on_a_word_boundary() {
    let long = "root cause of the runtime fixes never taking effect because the published \
                    runtime was built from an abandoned integration line";
    let got = truncate_words(long, 60);
    assert!(got.chars().count() <= 63, "{got}");
    assert!(got.ends_with("..."), "{got}");
    // Never mid-word: every word kept must be a whole word from the source.
    let kept = got.trim_end_matches("...").trim();
    for w in kept.split_whitespace() {
        assert!(long.split_whitespace().any(|s| s == w), "cut mid-word: {w}");
    }
}

#[test]
fn a_single_oversized_word_is_still_shown() {
    let got = truncate_words(&"x".repeat(200), 10);
    assert!(got.starts_with("xxxxxxxxxx"), "{got}");
    assert!(got.ends_with("..."), "{got}");
}

#[test]
fn the_pre_rename_board_is_retired_once_its_replacement_exists() {
    let dir = sheet("retire", "# d\nVersion: v1\n\n## Tasks\n- [ ] x\n");
    let agent = dir.join("agent-board.md");
    let legacy = dir.join("ai-board.md");
    std::fs::write(&agent, "---\nid: agent-board\n---\n").unwrap();
    std::fs::write(
        &legacy,
        "---\nid: ai-board\ntags: [board]\n---\n\n# AI board\n",
    )
    .unwrap();

    retire_ai_board(&Logger::new(dir.join("test.log"), false), &agent);
    assert!(!legacy.exists(), "the stale board is gone");
    assert!(agent.exists(), "its replacement is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

// THE NEGATIVE CONTROL. `ai-board.md` is a plausible name for something the human wrote
// by hand; only a file carrying the generator's own `id:` may be removed.
#[test]
fn a_hand_written_file_of_the_same_name_is_never_removed() {
    let dir = sheet("keep", "# d\nVersion: v1\n\n## Tasks\n- [ ] x\n");
    let agent = dir.join("agent-board.md");
    let mine = dir.join("ai-board.md");
    std::fs::write(&agent, "---\nid: agent-board\n---\n").unwrap();
    std::fs::write(&mine, "# my notes on the ai board idea\nkeep me\n").unwrap();

    retire_ai_board(&Logger::new(dir.join("test.log"), false), &agent);
    assert_eq!(
        std::fs::read_to_string(&mine).unwrap(),
        "# my notes on the ai board idea\nkeep me\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn retiring_is_a_no_op_when_there_is_nothing_to_retire() {
    let dir = sheet("noop", "# d\nVersion: v1\n\n## Tasks\n- [ ] x\n");
    let agent = dir.join("agent-board.md");
    std::fs::write(&agent, "---\nid: agent-board\n---\n").unwrap();
    retire_ai_board(&Logger::new(dir.join("test.log"), false), &agent); // must not panic on a missing file
    assert!(agent.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_board_row_keeps_the_case_the_human_typed() {
    // `task_key` lower-cases because it is a de-dup key; a display row must not.
    assert_eq!(
        render("- [ ] Fix PR #423 on Staging"),
        "Fix PR #423 on Staging"
    );
    assert_eq!(
        render("- [ ] Ship WidgetCo v1.13.0"),
        "Ship WidgetCo v1.13.0"
    );
}

#[test]
fn task_key_still_folds_case_for_matching() {
    // `ptask done "<query>"` resolves through `task_key`; case-folding it is the point.
    assert_eq!(md::task_key("- [ ] Fix PR #423"), "fix pr #423");
    assert_eq!(
        md::task_key("- [x] Fix PR #423"),
        md::task_key("- [ ] fix pr #423")
    );
}

#[test]
fn a_temp_dir_outside_the_vault_links_nothing_rather_than_dangling() {
    // `linked_name` must never emit a wikilink it cannot resolve. A sheet outside the
    // vault has no vault-relative address, so the heading stays a plain name.
    let dir = sheet(
        "outside",
        "# outside\nVersion: v0.1.0\n\n## Tasks\n- [ ] x\n",
    );
    let got = linked_name("outside", &dir);
    assert_eq!(got, "outside", "expected no link for an out-of-vault sheet");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_sheet_inside_the_vault_links_vault_relative() {
    // Vault-relative, NOT profile-root-relative: a root-relative target resolves only
    // for `personal` (whose root IS the vault) and dangles for every other org - the
    // failure `board_path` documents. bnb is the case that proves it.
    let vault = std::path::Path::new("/vault");
    assert_eq!(
        link_for(
            "widgetco",
            vault,
            Some(std::path::Path::new(
                "/vault/lab/biz/projects/current/widgetco/README.md"
            ))
        ),
        "[[lab/biz/projects/current/widgetco/README|widgetco]]"
    );
    assert_eq!(
        link_for(
            "agent-runtime",
            vault,
            Some(std::path::Path::new(
                "/vault/lab/projects/current/agent-runtime/README.md"
            ))
        ),
        "[[lab/projects/current/agent-runtime/README|agent-runtime]]"
    );
}

#[test]
fn a_sheet_outside_the_vault_is_never_linked() {
    // A dangling wikilink is worse than a plain heading, so the guard fails closed.
    let vault = std::path::Path::new("/vault");
    assert_eq!(
        link_for(
            "stray",
            vault,
            Some(std::path::Path::new("/tmp/x/README.md"))
        ),
        "stray"
    );
    assert_eq!(link_for("nosheet", vault, None), "nosheet");
}

#[test]
fn a_project_is_named_as_a_whole_word() {
    assert!(names_word("release: cut app today", "app"));
    assert!(names_word(
        "cut unity-core-playground",
        "unity-core-playground"
    ));
    assert!(!names_word("cut apple games", "app"));
    assert!(!names_word("cut my-app", "app"));
}

// The window's build state is its cut row's: a release row naming the project, gated in the
// window, nearest the due day. A far-off release (a festival demo) is another release.
#[test]
fn a_window_reads_its_build_off_its_cut_row() {
    let dir = sheet(
        "feed-cut",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] other\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] release(steam): cut games 14:00 #at/2026-11-19/1400\n\
             - [ ] release(deploy): festival demo for demo #at/2026-12-15/0900\n\
             - [ ] release(steam): cut other games #at/2026-11-19/1400\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    let (fp, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let frame = crate::window::Frame {
        opened: chrono::NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        due: Some(today),
        locked: None,
        cut: None,
        start: None,
        queued: false,
        carried: None,
    };
    let at = |h| today.and_hms_opt(h, 0, 0).unwrap();
    let build = |now, rows: &[FeedRow], done: &[FeedRow]| {
        cut_of(&fp, &frame, (rows, done), now).map(|c| (c.at.to_string(), c.build))
    };
    use crate::window::Build;
    // The festival demo is weeks past the due day: not this window's cut.
    let festival: Vec<FeedRow> = rows
        .iter()
        .filter(|r| r.text.contains("festival"))
        .cloned()
        .collect();
    assert_eq!(build(at(9), &festival, &[]), None);
    let own = rows
        .iter()
        .find(|r| r.text.contains("cut games"))
        .unwrap()
        .clone();
    // A row of another project counts only when its text names this one.
    let elsewhere = FeedRow {
        project: Some("elsewhere".into()),
        ..own.clone()
    };
    assert_eq!(build(at(9), &[elsewhere], &[]), None);
    // The project's own row in the window is its cut: held until its time, then queued.
    let cut = |b| Some(("2026-11-19 14:00:00".to_string(), b));
    assert_eq!(
        build(at(9), std::slice::from_ref(&own), &[]),
        cut(Build::Held)
    );
    assert_eq!(
        build(at(15), std::slice::from_ref(&own), &[]),
        cut(Build::Queued)
    );
    let doing = FeedRow {
        state: "doing",
        ..own.clone()
    };
    assert_eq!(build(at(15), &[doing], &[]), cut(Build::Building));
    let closed = FeedRow {
        state: "done",
        ..own.clone()
    };
    assert_eq!(
        build(at(20), &[], std::slice::from_ref(&closed)),
        cut(Build::Built)
    );
    // The previous release's cut, gated the day this window opened, is not this window's.
    let reopened = crate::window::Frame {
        opened: today,
        ..frame
    };
    assert_eq!(
        cut_of(&fp, &reopened, (&[], std::slice::from_ref(&closed)), at(20)).map(|c| c.build),
        None
    );
    let _ = std::fs::remove_dir_all(&dir);
}
