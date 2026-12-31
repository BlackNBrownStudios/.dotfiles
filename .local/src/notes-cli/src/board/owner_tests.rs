use super::tests::sheet;
use super::*;

// An `#owner/` tag is the feed's `owner`, the human's on a row with none. The section is the sheet's, whoever owns the row. `unbriefed` and the agent
// count are the agent-owned rows'.
#[test]
fn the_feed_owner_is_the_rows_owner_tag_else_the_human() {
    let dir = sheet(
        "feed-owner",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(x): handed to agents #high #owner/agent <!-- id:dm-1 -->\n\
             - [ ] decide(x): the human's call #high <!-- id:dm-2 -->\n\
             - [ ] fix(y): handed back #high #owner/human <!-- id:dm-3 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let got: Vec<(Option<&str>, Option<&str>)> = rows
        .iter()
        .map(|r| (r.wire.owner.as_deref(), r.wire.section.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (Some("agent"), Some("backlog")),
            (Some("human"), Some("backlog")),
            (Some("human"), Some("backlog")),
        ]
    );
    assert!(rows
        .iter()
        .all(|r| !r.wire.tags.iter().any(|t| t.starts_with("owner/"))));
    // NEGATIVE CONTROL: the untagged and the human-tagged rows are not the agents' to count or brief.
    assert_eq!(proj.wire.agent_open, 1);
    assert!(rows[0].unbriefed && !rows[1].unbriefed && !rows[2].unbriefed);
    let _ = std::fs::remove_dir_all(&dir);
}
