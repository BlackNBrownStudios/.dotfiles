use super::*;
use chrono::Local;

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
fn each_board_reads_its_owners_rows() {
    let dir = sheet(
        "demo",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] human task\n- [ ] tagged but still mine #ai\n- [x] done one\n",
    );
    write_agent_sheet(&dir, "- [ ] agent subtask\n");

    // The human board holds every open row the human owns: untagged rows are the human's, and a
    // stray tag that names no owner (#ai) does not move one.
    let human = project_block("demo", &dir, Lane::Human).unwrap();
    assert!(human.contains("## demo · v0.3.0 — 2 open"), "{human}");
    assert!(human.contains("human task"), "{human}");
    assert!(human.contains("tagged but still mine"), "{human}");
    assert!(
        !human.contains("agent subtask"),
        "the agent-owned row is the agents':\n{human}"
    );

    let agent = project_block("demo", &dir, Lane::Agent).unwrap();
    // The agent board lists its board rows under the tiers line.
    assert!(
        agent.contains("## demo · v0.3.0 — Open 1 | Release epics 0 | Epic backlog 0\n"),
        "{agent}"
    );
    assert!(agent.contains("- [ ] agent subtask"), "{agent}");
    assert!(!agent.contains("human task"), "{agent}");

    // the checked item counts for neither
    assert!(!human.contains("done one") && !agent.contains("done one"));

    let _ = std::fs::remove_dir_all(&dir);
}

// A sheet with no agent-owned row, only the human's and the empty `- [ ] ` slot, renders
// nothing on the agent board. Rendering those would bury the working boards under sixteen empty
// stanzas.
#[test]
fn a_sheet_with_no_agent_row_renders_nothing_on_the_agent_board() {
    let dir = sheet(
        "idlebot",
        "# idlebot\nVersion: v0.1.0\n\n## Tasks\n- [ ] mine only\n- [ ] \n",
    );
    assert!(project_block("idlebot", &dir, Lane::Agent).is_none());
    assert!(project_rollup_line("idlebot", &dir, Lane::Agent).is_none());
    let h = project_block("idlebot", &dir, Lane::Human).unwrap();
    assert!(h.contains("mine only"), "{h}");
    let _ = std::fs::remove_dir_all(&dir);
}

// The owner tag is the lane, so the `#aid` substring trap cannot exist on this path: a row
// tagged `#owner/agent` is an agent row whatever words it contains.
#[test]
fn a_row_is_classified_by_its_owner_tag_not_by_any_token_in_it() {
    let dir = sheet(
        "aidkit",
        "# aidkit\nVersion: v0.1.0\n\n## Tasks\n- [ ] restock #aid kit\n",
    );
    write_agent_sheet(&dir, "- [ ] audit the #aid inventory\n");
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
        "- [ ] fix(a): now <!-- id:dm-1 -->\n\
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
    let rows = rows_where("bnb", "demo", &dir, today, &with_id(&ids));
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.wire.id.clone().unwrap(),
                r.wire.state.as_str(),
                r.wire.owner.as_deref().unwrap(),
                r.wire.version.clone().unwrap(),
                r.wire.dup.clone(),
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
    assert!(
        rows[0].wire.raw.ends_with("<!-- id:dm-2 -->"),
        "{}",
        rows[0].wire.raw
    );
    // NEGATIVE CONTROL: an id that is not asked for, open on the board, is not printed.
    assert!(rows.iter().all(|r| r.wire.id.as_deref() != Some("dm-1")));
    let none = ["dm-77".to_string()];
    assert!(rows_where("bnb", "demo", &dir, today, &with_id(&none)).is_empty());
    // --dropped: every row closed undelivered, rolled ones too, and never an open row
    let gone = rows_where("bnb", "demo", &dir, today, &md::is_dropped);
    let gone: Vec<_> = gone.iter().filter_map(|r| r.wire.id.as_deref()).collect();
    assert_eq!(gone, ["dm-3", "dm-4", "dm-5"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_release_view_reads_both_owners_and_the_frozen_notes() {
    let dir = sheet("relview", RELEASE_SHEET);
    write_agent_sheet(
        &dir,
        "- [ ] agent open\n- [x] agent stale <!-- dropped: superseded -->\n",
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
    // The agent note holds rolled-off rows under two sections: each counts as its section.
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

/// Give a fixture project agent-owned rows: `body`'s Tasks rows on its sheet, `#owner/agent`.
pub(super) fn write_agent_sheet(dir: &std::path::Path, body: &str) {
    crate::agent_sheet::fixture::add_agent_rows(dir, body);
}

// done_old is the sweep's own roll-off rule read without a write: a row closed inside the
// window stays, one closed past it, or with no `done:` date, counts whatever its owner.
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
    write_agent_sheet(&dir, "- [x] undated close\n");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, _) = feed_for_dir("bnb", "demo", &dir, today);
    assert_eq!(
        proj.done_old, 2,
        "the 2020 row and the undated one, not today's"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// The strip's epic pair: open feature epics on the sheet, aimed at a release (any `#v`, the open
// one or a later one) or not. A standing epic, a closed one and a leaf are not counted.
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
    write_agent_sheet(&dir, "- [ ] fix(fleet): a row <!-- id:dm-8 -->\n");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    assert_eq!((proj.wire.epic_open, proj.wire.epic_backlog), (2, 1));
    let two = [proj, feed_for_dir("bnb", "demo", &dir, today).0];
    let t = totals_of(&rows, &two);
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
        "Open 1 | Release epics 2 | Epic backlog 1",
        "the agent lane reads its feed entry, not the rows passed in"
    );
    // Negative control: no sheet, no epics.
    let bare = sheet("feed-epics-bare", "");
    std::fs::remove_file(bare.join("README.md")).unwrap();
    assert_eq!(crate::epics::strip_counts(&bare), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}

// `open` is `agent + human` and the agent rows started: a parked agent row is on the board and an agent epic is in neither
// count, so the bar's A + H and the Overview's Tasks card read the same rows (333 vs 253 + 71).
#[test]
fn open_is_every_task_and_agent_the_rows_nobody_started_with_a_parked_row_in_and_an_epic_out() {
    let dir = sheet(
        "feed-open-sum",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] human task <!-- id:dm-1 -->\n- [/] human doing <!-- id:dm-2 -->\n",
    );
    write_agent_sheet(
        &dir,
        "- [ ] fix(a): a plain row <!-- id:dm-3 -->\n\
         - [/] fix(a): a started row <!-- id:dm-4 -->\n\
         - [ ] fix(a): a parked row #hold/row-dm-5 <!-- id:dm-5 -->\n\
         - [ ] epic(a): an agent epic <!-- id:dm-6 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    assert!(
        rows.iter().any(|r| r.wire.parked),
        "the fixture has a parked row"
    );
    let t = totals_of(&rows, &[proj]);
    assert_eq!(
        (t.human, t.agent),
        (2, 2),
        "dm-5 counts; dm-4 is started and dm-6 an epic"
    );
    assert_eq!(
        t.open,
        t.agent + t.human + 1,
        "every task: the two open counts and the agent row started"
    );
    assert_eq!(t.doing, 2, "doing follows the same rows");
    assert_eq!(t.running + t.queued, t.doing);
    let _ = std::fs::remove_dir_all(&dir);
}

// A demo project for the feed tests: three open rows the human owns (one later, one closed), one
// the agent owns, and a playtest.md left from the retired lane (2026-12-01), read by nothing.
fn demo_feed(name: &str) -> (std::path::PathBuf, FeedProject, Vec<FeedRow>) {
    let dir = sheet(
        name,
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] ship it #urgent #c1102 #v0.3.0 #due1110\n- [/] in flight\n- [x] closed\n\n\
             - [ ] later one #v0.4.0\n",
    );
    write_agent_sheet(
            &dir,
            "- [ ] fix(fleet): break it down #low #tier/2 #requested #keep #size/m <!-- id:dm-7 ask:Ab12 -->\n",
        );
    std::fs::write(
        dir.join("playtest.md"),
        "# Playtest\n\n## Arena\n- [ ] spawn 4 bots <!-- pr:812 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    (dir, proj, rows)
}

// A picker that files work leaves a draft out, so the feed carries each project's stage.
#[test]
fn the_feed_carries_the_sheet_stage() {
    let dir = sheet(
        "feed-stage",
        "# sketch\nVersion: v0.1.0 #draft\n\n## Tasks\n- [ ] one\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, _) = feed_for_dir("personal", "sketch", &dir, today);
    assert_eq!(proj.wire.stage.as_deref(), Some("draft"));
    let _ = std::fs::remove_dir_all(&dir);
}

// The feed is what both board UIs read: both owners, one count, an open agent row in the sheet's
// own section.
#[test]
fn the_feed_reads_both_owners_into_one_count() {
    let (dir, proj, rows) = demo_feed("feed-count");
    assert_eq!(
        (proj.wire.open, proj.wire.agent_open),
        (2, 1),
        "the later row and the closed row are not on the board"
    );
    assert_eq!(proj.wire.version.as_deref(), Some("v0.3.0"));
    assert_eq!(proj.wire.stage, None, "no stage tag on the sheet");
    let mut with_focus = rows.clone();
    with_focus.push(FeedRow {
        wire: board_feed::Row {
            owner: None,
            ..rows[0].wire.clone()
        },
        ..rows[0].clone()
    });
    assert_eq!(
        Totals {
            profiles: vec![],
            ..totals_of(&with_focus, std::slice::from_ref(&proj))
        },
        Totals {
            open: 3,
            doing: 1,
            queued: 1,
            human: 2,
            agent: 1,
            ..Default::default()
        },
        "the board's count: every open row of the sheet, never a Focus or closed row"
    );
    let owners: Vec<Option<&str>> = rows.iter().map(|r| r.wire.owner.as_deref()).collect();
    assert_eq!(owners, [Some("human"), Some("human"), Some("agent")]);
    let open_agent: Vec<Option<&str>> = rows
        .iter()
        .filter(|r| r.wire.owner.as_deref() == Some("agent") && r.wire.state == "open")
        .map(|r| r.wire.section.as_deref())
        .collect();
    assert_eq!(
        open_agent,
        [Some("backlog")],
        "an open agent row is under Backlog, as on the swept sheet"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// Each row parsed into the shared fields, and `raw` exactly the line so `ptask --exact` can find it again.
#[test]
fn the_feed_parses_each_row_into_one_row_shape() {
    let (dir, _, rows) = demo_feed("feed-rows");
    let r = &rows[0];
    assert_eq!(r.wire.text, "ship it");
    assert_eq!(
        (r.wire.state.as_str(), r.wire.priority.as_str()),
        ("open", "urgent")
    );
    assert_eq!(
        r.wire.tags,
        ["due1110"],
        "priority, version and created have their own fields"
    );
    assert_eq!(r.wire.since.as_deref(), Some("2026-11-02"));
    assert_eq!(r.wire.version.as_deref(), Some("v0.3.0"));
    assert_eq!((r.wire.tier, r.wire.requested), (None, false));
    assert_eq!(r.wire.raw, "- [ ] ship it #urgent #c1102 #v0.3.0 #due1110");
    assert_eq!(r.wire.line, 5);

    let r = &rows[1];
    assert_eq!(
        (r.wire.state.as_str(), r.wire.priority.as_str()),
        ("doing", "normal"),
        "untagged means normal"
    );

    let r = &rows[2];
    assert_eq!(
        (r.wire.priority.as_str(), r.wire.tags.clone()),
        ("low", vec!["keep".to_string()]),
        "tier, requested and size have their own fields"
    );
    assert_eq!(
        (
            r.wire.id.as_deref(),
            r.wire.r#type.as_deref(),
            r.wire.area.as_deref()
        ),
        (Some("dm-7"), Some("fix"), Some("fleet"))
    );
    assert_eq!(r.wire.size.as_deref(), Some("m"));
    assert_eq!((r.wire.tier, r.wire.requested), (Some(2), true));
    assert_eq!(r.wire.project.as_deref(), Some("demo"));
    assert_eq!(r.wire.marker.as_deref(), Some("id:dm-7 ask:Ab12"));
    assert!(
        r.wire.sheet.ends_with("README.md") && !r.wire.sheet.contains("agent/"),
        "the one sheet: {}",
        r.wire.sheet
    );

    // The serialized names are the contract the UIs read.
    let v = serde_json::to_value(&rows[0]).unwrap();
    for k in FEED_KEYS {
        assert!(v.get(k).is_some(), "missing {k}: {v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// The serialized names of a feed row: the contract the UIs read.
const FEED_KEYS: [&str; 31] = [
    "profile",
    "project",
    "version",
    "state",
    "priority",
    "tier",
    "requested",
    "id",
    "type",
    "area",
    "size",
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
    "unbriefed",
    "section",
    "rank",
    "fault",
    "due",
    "parent",
    "weight",
    "closed",
    "prs",
];

// The dispatch-relevant tags are fields, not strings a UI greps out of `tags`: the row's own
// target release, `#plan` as the mode, `#go` and an `#ask/` gate.
#[test]
fn a_row_carries_its_target_mode_go_and_ask_gate_as_fields() {
    let sheet = std::path::Path::new("README.md");
    let row = |line: &str| {
        let o = Origin {
            profile: "p",
            project: Some("demo"),
            owner: Some(Lane::Agent),
            version: Some("v0.3.0"),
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

// `fault` is the rank's own fault bit, so a reader (fleet-dispatch's why) labels a fault of any
// type the same as the rank orders it: a `fix(...)` row and a fault `#why/` reason are faults,
// a plain or a non-fault reason is not.
#[test]
fn a_row_carries_the_rank_fault_bit() {
    let sheet = std::path::Path::new("README.md");
    let fault = |line: &str| {
        let o = Origin {
            profile: "p",
            project: Some("demo"),
            owner: Some(Lane::Agent),
            version: Some("v0.3.0"),
            sheet,
            sheet_row: true,
            aim: None,
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let r = feed_row(&o, (1, line), Vec::new(), today);
        assert_eq!(serde_json::to_value(&r).unwrap()["fault"], r.fault);
        r.fault
    };
    assert!(fault("- [ ] fix(x): a #high <!-- id:dm-1 -->"));
    assert!(fault(
        "- [ ] feat(x): b #high #why/access-hole <!-- id:dm-2 -->"
    ));
    assert!(fault(
        "- [ ] chore(x): c #high #why/blocks-work <!-- id:dm-3 -->"
    ));
    // Negative controls: a feat with no reason and one with a non-fault reason.
    assert!(!fault("- [ ] feat(x): d #high <!-- id:dm-4 -->"));
    assert!(!fault(
        "- [ ] feat(x): e #high #why/requested <!-- id:dm-5 -->"
    ));
}

// `unbriefed` is doctor's `no brief` test on one row (`needs_brief`), read by
// `notes inbox-plan --backfill`: an open agent row with no goal+check is unbriefed; a briefed
// row, an exempt one, a closed one and a human-lane row are not.
#[test]
fn an_open_agent_row_with_no_brief_is_unbriefed() {
    let sheet = std::path::Path::new("README.md");
    let row = |owner: &'static str, line: &str, details: &[&str]| {
        let o = Origin {
            profile: "p",
            project: Some("demo"),
            owner: Lane::parse(owner),
            version: Some("v0.3.0"),
            sheet,
            sheet_row: true,
            aim: None,
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let details = details.iter().map(|d| d.to_string()).collect();
        feed_row(&o, (1, line), details, today).unbriefed
    };
    let bare = "- [ ] fix(x): a one-liner #high <!-- id:dm-1 -->";
    assert!(row("agent", bare, &[]));
    assert!(
        row("agent", bare, &["goal: g"]),
        "a goal alone is half a brief"
    );
    assert!(row(
        "agent",
        "- [/] fix(x): doing #high <!-- id:dm-2 -->",
        &[]
    ));
    // Negative controls.
    assert!(!row("agent", bare, &["goal: g", "check: c"]));
    assert!(!row("agent", bare, &["item: some-plan-p1"]));
    assert!(!row(
        "agent",
        "- [ ] epic(x): an outcome <!-- id:dm-3 -->",
        &[]
    ));
    assert!(!row(
        "agent",
        "- [ ] check(watch): web flipped red <!-- id:dm-4 -->",
        &[]
    ));
    assert!(!row(
        "agent",
        "- [x] fix(x): closed <!-- id:dm-5 pr:1 -->",
        &[]
    ));
    assert!(!row("human", bare, &[]));
}

// `unready` is the board door's own ready check on one row (`ready::unready`), read by
// `kblab item where`: an open agent row sized L says why; a ready one, a closed one and a
// human-lane row carry nothing, so the key is absent from the feed.
#[test]
fn an_open_agent_row_the_door_refuses_says_why() {
    let sheet = std::path::Path::new("README.md");
    let row = |owner: &'static str, line: &str| {
        let o = Origin {
            profile: "p",
            project: Some("demo"),
            owner: Lane::parse(owner),
            version: Some("v0.3.0"),
            sheet,
            sheet_row: true,
            aim: None,
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let brief = vec!["goal: g".to_string(), "check: c".to_string()];
        feed_row(&o, (1, line), brief, today)
    };
    let large = "- [ ] fix(x): too big #size/l <!-- id:dm-1 -->";
    let why = row("agent", large).unready;
    assert_eq!(why.len(), 1, "{why:?}");
    assert!(why[0].starts_with("#size/l"), "{why:?}");
    // Negative controls.
    let ready = row("agent", "- [ ] fix(x): fine #size/m <!-- id:dm-2 -->");
    assert!(ready.unready.is_empty());
    let v = serde_json::to_value(&ready).unwrap();
    assert!(v.get("unready").is_none(), "absent when ready: {v}");
    assert!(
        row("agent", "- [x] fix(x): too big #size/l <!-- id:dm-3 -->")
            .unready
            .is_empty()
    );
    assert!(row("human", large).unready.is_empty());
}

// The feed says where the sweep lays each row out and in what order, so a view groups and
// sorts by `section` and `rank` instead of deriving its own.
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
    let got: Vec<(Option<&str>, Option<&str>)> = rows
        .iter()
        .map(|r| (r.wire.id.as_deref(), r.wire.section.as_deref()))
        .collect();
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
    assert_eq!(child.wire.due.as_deref(), Some("2026-11-10"));
    assert_eq!(child.wire.parent.as_deref(), Some("dm-1"));
    assert_eq!(child.wire.weight, 3);
    assert!(
        child.wire.rank < rows[4].wire.rank,
        "due tomorrow and #urgent rank ahead of a plain #low"
    );
    assert_eq!(
        child.wire.rank,
        crate::rank::of(&child.wire.raw, today).key()
    );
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
            owner: Some(Lane::Agent),
            version: Some("v1"),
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
        urgent_findings(&all, today),
        [
            "aged 2 urgent (1 older than 3d)",
            "epic 1 urgent (1 older than 3d)",
            "pile 6 urgent (0 older than 3d)"
        ]
    );
}

// An epic ranks and shows as its most urgent open row, whoever owns it, whatever tag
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
    write_agent_sheet(
        &dir,
        "- [ ] fix(a): the fault #urgent #of/dm-1 <!-- id:dm-7 -->\n\
             - [ ] chore(a): tidy #low #of/dm-1 <!-- id:dm-8 -->\n\
             - [/] chore(b): sweep #low #of/dm-2 <!-- id:dm-9 -->\n\
             - [ ] chore(b): untagged #of/dm-2 <!-- id:dm-10 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let row = |id: &str| {
        rows.iter()
            .find(|r| r.wire.id.as_deref() == Some(id))
            .unwrap()
    };
    let got: Vec<(&str, bool)> = ["dm-1", "dm-2", "dm-3"]
        .iter()
        .map(|id| (row(id).wire.priority.as_str(), row(id).untriaged))
        .collect();
    assert_eq!(
        got,
        [("urgent", false), ("normal", false), ("empty", false)]
    );
    assert!(
        row("dm-1").wire.rank < row("dm-2").wire.rank,
        "urgent child first"
    );
    assert!(row("dm-2").wire.rank < row("dm-3").wire.rank, "empty sinks");
    let low = row("dm-8");
    assert_eq!(
        row("dm-3").wire.rank / 1_000_000,
        low.wire.rank / 1_000_000,
        "empty ranks as #low"
    );
    // NEGATIVE CONTROL: a leaf keeps its own tag's word and rank.
    assert_eq!((low.wire.priority.as_str(), low.untriaged), ("low", false));
    assert_eq!(low.wire.rank, crate::rank::of(&low.wire.raw, today).key());
    assert!(row("dm-10").untriaged);
    let _ = std::fs::remove_dir_all(&dir);
}

// A row aimed at the head's `Target:` version, here an agent-owned row under a human-owned
// epic, carries the target day in `release_due` and ranks as due on it; `due` stays its own.
#[test]
fn a_row_aimed_at_the_target_ranks_by_the_target_day() {
    let dir = sheet(
        "feedaim",
        "# demo\nVersion: v0.3.0\nTarget: v0.3.0 2026-11-10\n\n## Tasks\n\
             - [ ] epic(app): ship #v0.3.0 <!-- id:dm-1 -->\n",
    );
    write_agent_sheet(
        &dir,
        "- [ ] plain #low #c1001 <!-- id:dm-2 -->\n\
             - [ ] aimed #low #c1002 #of/dm-1 <!-- id:dm-3 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let row = |id: &str| {
        rows.iter()
            .find(|r| r.wire.id.as_deref() == Some(id))
            .unwrap()
    };
    let (plain, aimed) = (row("dm-2"), row("dm-3"));
    assert_eq!(aimed.release_due.as_deref(), Some("2026-11-10"));
    assert_eq!(aimed.wire.due, None);
    assert_eq!(plain.release_due, None);
    assert!(
        aimed.wire.rank < plain.wire.rank,
        "{} vs {}",
        aimed.wire.rank,
        plain.wire.rank
    );
    // The feed's rank is the sweep's ordering rank, aim included, not the own-tags rank
    // pinning reads.
    let aim = crate::rank::Aim::of(&dir);
    assert_eq!(
        aimed.wire.rank,
        crate::rank::aimed(&aimed.wire.raw, today, aim.as_ref()).key()
    );
    assert_ne!(
        aimed.wire.rank,
        crate::rank::of(&aimed.wire.raw, today).key()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// Done lists finished work, newest first: the sheet's `### Done` by default, and with a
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
        "- [x] agent fix <!-- id:dm-3 done:2026-11-09 pr:70 -->\n\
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
    let ids = |rows: Vec<FeedRow>| -> Vec<(String, String)> {
        rows.into_iter()
            .map(|r| (r.wire.id.unwrap_or_default(), r.wire.owner.unwrap()))
            .collect()
    };
    let sheet_only = done_for_dir("bnb", "demo", &dir, today, Closed::Sheet);
    assert_eq!(sheet_only[0].wire.section.as_deref(), Some("done"));
    assert_eq!(sheet_only[0].wire.state, "done");
    assert_eq!(sheet_only[0].wire.prs, ["70"]);
    assert_eq!(sheet_only[1].wire.version.as_deref(), Some("v0.3.1"));
    // dm-7 is aimed past the open version and still closed: a gate on it must see it.
    assert_eq!(
        ids(sheet_only),
        [
            ("dm-3".into(), "agent".into()),
            ("dm-7".into(), "agent".into()),
            ("dm-1".into(), "human".into())
        ]
    );
    assert_eq!(
        ids(done_for_dir("bnb", "demo", &dir, today, Closed::Last(14))),
        [
            ("dm-3".into(), "agent".into()),
            ("dm-7".into(), "agent".into()),
            ("dm-1".into(), "human".into()),
            ("dm-6".into(), "human".into()),
            ("dm-4".into(), "agent".into()),
        ],
        "the window reads the rolled rows and leaves the ancient one out"
    );
    // `Rolled` is what a count of an epic's closed rows reads: the ancient row too, no window.
    let all = done_for_dir("bnb", "demo", &dir, today, Closed::Rolled);
    assert_eq!(all.len(), 3, "every rolled row, no sheet row");
    assert_eq!(
        all.iter()
            .filter(|r| r.wire.tags.iter().any(|t| t == "of/dm-9"))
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
    let dir = sheet(
        "feeddetails",
        "# demo\n\n## Tasks\n- [ ] bare\n\
         - [ ] planned one <!-- id:dm-1 -->\n  goal: it works\n  check: a test\n\
         - [ ] bare one <!-- id:dm-2 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let got: Vec<(&str, Vec<String>)> = rows
        .iter()
        .map(|r| (r.wire.text.as_str(), r.details.clone()))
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
    let got: Vec<(Option<&str>, &str, Option<&str>, usize)> = rows
        .iter()
        .map(|r| {
            (
                r.wire.owner.as_deref(),
                r.wire.text.as_str(),
                r.wire.project.as_deref(),
                r.wire.line,
            )
        })
        .collect();
    assert_eq!(got, [(None, "board ui", None, 4), (None, "going", None, 6)]);
    assert_eq!(rows[0].wire.priority, "urgent");
    assert!(focus_rows("personal", &dir.join("absent.md"), today).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_with_no_sheet_is_still_in_the_feed_with_no_rows() {
    let dir = sheet("feedbare", "# prose only\n");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("personal", "bare", &dir, today);
    assert!(rows.is_empty());
    assert_eq!((proj.wire.version, proj.wire.open), (None, 0));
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
    write_agent_sheet(&dir, "- [ ] push nightly-sync dedup fix\n");
    let l = project_rollup_line("folded", &dir, Lane::Human).unwrap();

    assert_eq!(l.lines().count(), 1, "a rollup must stay one line:\n{l}");
    assert!(!l.contains("- [ ]"), "no checkboxes in a rollup:\n{l}");
    assert!(l.contains("v0.0.1 - 1 open"), "{l}");
    assert!(l.contains("next: a human item"), "{l}");
    assert!(
        !l.contains("nightly-sync"),
        "the agent-owned row is not the human's:\n{l}"
    );

    // and the same project on the agent board shows what it left in flight
    let a = project_rollup_line("folded", &dir, Lane::Agent).unwrap();
    assert!(
        a.contains("v0.0.1 - Open 1 | Release epics 0 | Epic backlog 0"),
        "{a}"
    );
    assert!(
        a.contains("next: push nightly-sync dedup fix"),
        "next is a board row:\n{a}"
    );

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
        "- [ ] release(steam): cut games 14:00 #at/2026-11-19/1400\n\
             - [ ] release(deploy): festival demo for demo #at/2026-12-15/0900\n\
             - [ ] release(steam): cut other games #at/2026-11-19/1400\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    let (fp, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let frame = crate::window::Frame {
        opened: chrono::NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(),
        due: Some(today),
        ..Default::default()
    };
    let at = |h| today.and_hms_opt(h, 0, 0).unwrap();
    let build = |now, rows: &[FeedRow], done: &[FeedRow]| {
        cut_of(&fp, &frame, (rows, done), now).map(|c| (c.at.to_string(), c.build))
    };
    use crate::window::Build;
    // The festival demo is weeks past the due day: not this window's cut.
    let festival: Vec<FeedRow> = rows
        .iter()
        .filter(|r| r.wire.text.contains("festival"))
        .cloned()
        .collect();
    assert_eq!(build(at(9), &festival, &[]), None);
    let own = rows
        .iter()
        .find(|r| r.wire.text.contains("cut games"))
        .unwrap()
        .clone();
    // A row of another project counts only when its text names this one.
    let mut elsewhere = own.clone();
    elsewhere.wire.project = Some("elsewhere".into());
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
    let mut doing = own.clone();
    doing.wire.state = "doing".into();
    assert_eq!(build(at(15), &[doing], &[]), cut(Build::Building));
    let mut closed = own.clone();
    closed.wire.state = "done".into();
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

// A blocker ranks at the most urgent open row waiting on it: the open feed and the id lookup
// agent-queue's order reads (item-list --order, storyprio::row_prios) print the same lifted
// priority and rank.
#[test]
fn a_blocker_prints_the_priority_of_the_rows_waiting_on_it() {
    let dir = sheet(
        "lift",
        "# demo\nVersion: v0.5.5\n\n## Tasks\n- [ ] fix(a): human row <!-- id:dm-9 -->\n",
    );
    write_agent_sheet(
        &dir,
        "- [/] feat(a): head #size/m #normal #c1209 <!-- id:dm-1 -->\n\
             - [ ] feat(a): next #normal #after/dm-1 #c1209 <!-- id:dm-2 -->\n\
             - [ ] feat(a): third #high #after/dm-2 #c1209 <!-- id:dm-3 -->\n\
             - [ ] feat(b): plain #normal #c1209 <!-- id:dm-4 -->\n\
             - [x] feat(c): closed #urgent #after/dm-4 <!-- id:dm-5 -->\n\
             - [ ] feat(d): later #urgent #v0.9.0 #after/dm-4 #c1209 <!-- id:dm-6 -->\n",
    );
    let today = Local::now().date_naive();
    let (_, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let of = |rows: &[FeedRow], id: &str| {
        rows.iter()
            .find(|r| r.wire.id.as_deref() == Some(id))
            .map(|r| {
                (
                    r.wire.priority.clone(),
                    r.lifted.clone().map(|l| (l.prio, l.by)),
                    r.wire.rank,
                )
            })
            .unwrap()
    };
    let (own, lift, head) = of(&rows, "dm-1");
    assert_eq!(lift, Some(("high", "dm-2".to_string())));
    assert_eq!(
        own, "normal",
        "priority stays the row's own tag, which triage reads"
    );
    let (_, _, third) = of(&rows, "dm-3");
    assert_eq!(
        head / 1_000_000,
        third / 1_000_000,
        "it ranks with the high rows"
    );
    let ids: Vec<String> = ["dm-1", "dm-4"].map(String::from).to_vec();
    let by_id = rows_where("bnb", "demo", &dir, today, &with_id(&ids));
    assert_eq!(
        of(&by_id, "dm-1"),
        of(&rows, "dm-1"),
        "the id lookup agrees"
    );
    // NEGATIVE CONTROLS: a row nothing open in the open version waits on keeps its own rank (a
    // closed row, or one aimed at a later release, holds nothing), in the feed and the id lookup
    // alike, and the row's own line is never rewritten.
    assert_eq!(of(&rows, "dm-4").0, "normal");
    assert_eq!(of(&rows, "dm-4").1, None);
    assert_eq!(of(&by_id, "dm-4"), of(&rows, "dm-4"));
    let sheet_text = std::fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(sheet_text.contains("head #size/m #normal"), "{sheet_text}");
    let _ = std::fs::remove_dir_all(&dir);
}
