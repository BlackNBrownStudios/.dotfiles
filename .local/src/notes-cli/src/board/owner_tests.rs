use super::tests::{sheet, write_agent_sheet};
use super::*;

// An `#owner/` tag is the feed's `owner`, null on a row with none. `lane`, the section and the agent
// count stay the sheet's: readers write back through the lane until P4. `unbriefed` is the owner's.
#[test]
fn the_feed_owner_is_the_rows_owner_tag_and_its_lane_stays_the_sheet() {
    let dir = sheet(
        "feed-owner",
        "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(x): handed to agents #high #owner/agent <!-- id:dm-1 -->\n\
             - [ ] decide(x): the human's call #high <!-- id:dm-2 -->\n",
    );
    write_agent_sheet(
        &dir,
        "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(y): handed back #high #owner/human <!-- id:dm-3 -->\n",
    );
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
    let got: Vec<(&str, Option<&str>, Option<&str>)> =
        rows.iter().map(|r| (r.lane, r.owner, r.section)).collect();
    assert_eq!(
        got,
        [
            ("human", Some("agent"), Some("backlog")),
            ("human", None, Some("backlog")),
            ("agent", Some("human"), Some("board")),
        ]
    );
    assert!(rows
        .iter()
        .all(|r| !r.tags.iter().any(|t| t.starts_with("owner/"))));
    // Only the row on the agent sheet counts there; the agent-owned row is asked for a brief,
    // whichever sheet holds it, and the human-owned one on the agent sheet is not (ar-7683 P2).
    assert_eq!(proj.wire.agent_open, 1);
    assert!(rows[0].unbriefed && !rows[1].unbriefed && !rows[2].unbriefed);
    let _ = std::fs::remove_dir_all(&dir);
}
