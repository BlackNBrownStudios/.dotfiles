use super::tests::sheet;
use super::*;

// `notes board --json --epics` reads the open epic rows alone, each the same row the whole feed
// gives it, ranked by its children on either lane (ar-9144).
#[test]
fn the_epics_read_gives_the_feeds_epic_rows() {
    let dir = sheet(
        "feedepicsonly",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] epic(a): hot one #low <!-- id:dm-1 -->\n\
             - [ ] fix(a): a leaf #high #of/dm-1 <!-- id:dm-2 -->\n\
             - [ ] epic(b): nothing open <!-- id:dm-3 -->\n",
    );
    let agent = crate::projects::agent_dir(&dir);
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::write(
        agent.join("README.md"),
        "# demo agent\n\n## Tasks\n\
             - [ ] fix(a): the fault #urgent #of/dm-1 <!-- id:dm-4 -->\n\
             - [ ] epic(c): an agent epic <!-- id:dm-5 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let json = |r: &FeedRow| serde_json::to_string(r).unwrap();
    let (_, all) = feed_for_dir("bnb", "demo", &dir, today);
    let want: Vec<String> = (all.iter())
        .filter(|r| r.r#type.as_deref() == Some("epic"))
        .map(json)
        .collect();
    let got = open_rows_for_dir("bnb", "demo", &dir, today, true).rows;
    assert_eq!(got.iter().map(json).collect::<Vec<_>>(), want);
    let ids: Vec<_> = got.iter().filter_map(|r| r.id.as_deref()).collect();
    assert_eq!(ids, ["dm-1", "dm-3", "dm-5"]);
    assert_eq!(got[0].priority, "urgent", "ranked by its agent-lane child");
    // NEGATIVE CONTROL: the whole read keeps the leaves.
    assert_eq!(all.len(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

// Its `done` half: each sheet's closed epics, the same rows the Done read gives them, and no
// closed leaf or rolled row.
#[test]
fn the_epics_read_gives_the_done_reads_epic_rows() {
    let dir = sheet(
        "feedepicsdone",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] open\n\n---\n### Done\n\
             - [x] epic(a): closed one <!-- id:dm-1 done:2026-11-08 -->\n\
             - [x] fix(a): a closed leaf #of/dm-1 <!-- id:dm-2 done:2026-11-08 pr:63 -->\n",
    );
    super::tests::write_agent_sheet(
        &dir,
        "# demo - agent board\n\n## Tasks\n- [ ] \n\n---\n### Done\n\
             - [x] epic(b): an agent epic <!-- id:dm-3 done:2026-11-09 -->\n",
    );
    std::fs::create_dir_all(dir.join("agent/versions")).unwrap();
    std::fs::write(
        dir.join("agent/versions/v0.2.0.md"),
        "# v0.2.0\n\n## Done rows\n- [x] epic(c): rolled <!-- id:dm-4 done:2026-11-01 -->\n",
    )
    .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    let json = |r: &FeedRow| serde_json::to_string(r).unwrap();
    let all = done_for_dir("bnb", "demo", &dir, today, Closed::Sheet);
    let want: Vec<String> = (all.iter())
        .filter(|r| r.r#type.as_deref() == Some("epic"))
        .map(json)
        .collect();
    let got = done_for_dir("bnb", "demo", &dir, today, Closed::SheetEpics);
    assert_eq!(got.iter().map(json).collect::<Vec<_>>(), want);
    let mut ids: Vec<_> = got.iter().filter_map(|r| r.id.as_deref()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["dm-1", "dm-3"]);
    // NEGATIVE CONTROL: the whole Done read keeps the closed leaf.
    assert_eq!(all.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}
