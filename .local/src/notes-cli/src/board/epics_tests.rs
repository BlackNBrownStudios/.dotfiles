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
