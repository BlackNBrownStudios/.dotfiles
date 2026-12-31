use super::*;
use agent_core::board_feed::missing_row_keys;

fn origin<'a>(sheet: &'a std::path::Path, project: Option<&'static str>) -> Origin<'a> {
    Origin {
        profile: "p",
        project,
        owner: project.map(|_| Lane::Agent),
        version: project.map(|_| "v0.3.0"),
        sheet,
        sheet_row: project.is_some(),
        aim: None,
    }
}

// The writer sends every key agent-core's `board_feed::Row` reads, so hub-core reading the feed
// through it never defaults a field the CLI renamed or dropped (board-feed-row plan, P1).
#[test]
fn a_feed_row_carries_every_key_the_wire_row_reads() {
    let sheet = std::path::Path::new("README.md");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    for (project, line) in [
        (
            Some("demo"),
            "- [ ] fix(x): a #high #size/s #of/dm-1 <!-- id:dm-2 -->",
        ),
        (
            Some("demo"),
            "- [x] feat(x): b <!-- id:dm-3 done:2026-12-30 pr:7 -->",
        ),
        (None, "- [ ] call the bank #urgent"),
    ] {
        let row = feed_row(&origin(sheet, project), (1, line), Vec::new(), today);
        let sent = serde_json::to_value(&row).unwrap();
        assert_eq!(missing_row_keys(&sent), Vec::<String>::new(), "{line}");
    }
}
