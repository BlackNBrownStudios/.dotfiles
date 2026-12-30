//! [`FeedRow::on_agent_board`]: the rows the tiers line's Open counts, the hub's OPEN tile.

use super::{totals_of, FeedProject, FeedRow, Totals};
use agent_core::board_count::{count, place, record_file, BoardCount, Counted, Record};

impl FeedRow {
    /// Open, and its `#at/` gate is still ahead ([`crate::at_gate::feed_label`]): dispatch cannot
    /// start it before then, and a human row counts from its date. A started row is never held. The one place the feed decides it; hub-core reads it as `tasks::Row::held`.
    pub(super) fn held(&self) -> bool {
        self.state == "open" && self.held_until.is_some()
    }

    /// On the agent board the tiers line's Open counts: an agent-lane row, open or doing, never
    /// an epic. A row that cannot start yet, held to a date, parked or in its sheet's `## Waiting`
    /// ([`FeedProject`]'s `waiting`), is on it, and [`sort`] says why it waits. The hub's OPEN tile
    /// lists the same rows (hub-core `tasks::Row::in_state("open")`); hub-core cannot link this
    /// crate, so `tests/fixtures/agent-board.tsv` pins both rules to one table.
    pub(super) fn on_agent_board(&self) -> bool {
        self.owner == Some("agent")
            && self.state != "done"
            && self.r#type.as_deref() != Some("epic")
    }

    /// Counted in the feed's `totals.open`: a human-lane row that is open or doing, never an
    /// epic, held to a date nor in `## Waiting`, or an agent-lane row [`Self::on_agent_board`] passes, so `open` is
    /// `agent + human` by these two rules and no row is in one count and not the other.
    pub(super) fn on_board(&self) -> bool {
        match self.owner {
            Some("human") => {
                self.state != "done"
                    && self.r#type.as_deref() != Some("epic")
                    && self.section != Some("waiting")
                    && !self.held()
            }
            Some("agent") => self.on_agent_board(),
            _ => false,
        }
    }
}

/// The feed's totals, its agent board sorted by the record dispatch last wrote on this machine.
pub(super) fn totals(rows: &mut [FeedRow], projects: &mut [FeedProject]) -> Totals {
    let record = Record::read(&record_file(), chrono::Local::now().timestamp());
    Totals {
        board: Some(sort(rows, projects, record.as_ref())),
        ..totals_of(rows, projects)
    }
}

/// Give each row of the agent board, `projects`' waiting rows included, its group from dispatch's
/// record and count them, the feed's `totals.board`.
pub(super) fn sort(
    rows: &mut [FeedRow],
    projects: &mut [FeedProject],
    record: Result<&Record, &String>,
) -> BoardCount {
    let by = record.ok().map(Record::by_row);
    let waiting = projects.iter_mut().flat_map(|p| &mut p.waiting);
    let mut board: Vec<&mut FeedRow> = (rows.iter_mut().chain(waiting))
        .filter(|r| r.on_agent_board())
        .collect();
    for r in &mut board {
        let (project, id) = (r.project.as_deref(), r.id.as_deref());
        r.group = place(
            r.state == "doing",
            project.unwrap_or_default(),
            id.unwrap_or_default(),
            by.as_ref(),
        );
    }
    count(
        board.iter().map(|r| Counted {
            project: r.project.as_deref().unwrap_or_default(),
            id: r.id.as_deref().unwrap_or_default(),
            text: &r.text,
            group: r.group.as_ref(),
        }),
        record.map(|r| r.as_of).map_err(String::clone),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sheet, write_agent_sheet};
    use super::super::*;
    use super::sort;
    use agent_core::board_count::Record;

    // Open is the OPEN tile's count: hub-core cannot link this crate, so both suites read one
    // table (`tests/fixtures/agent-board.tsv`) and pin their rule to it.
    #[test]
    fn on_agent_board_matches_the_shared_agent_board_fixture() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let sheet = std::path::Path::new("README.md");
        let mut n = 0;
        let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
        for l in rows {
            let [owner, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
                panic!("five columns: {l}")
            };
            let owner = Some(Lane::parse(owner).unwrap_or_else(|| panic!("owner: {l}")));
            let mark = match state {
                "open" => " ",
                "doing" => "/",
                "done" => "x",
                _ => panic!("state: {l}"),
            };
            let gate = if gate == "-" {
                String::new()
            } else {
                format!(" #{gate}")
            };
            let o = Origin {
                profile: "p",
                project: Some("demo"),
                owner,
                version: Some("v0.3.0"),
                sheet,
                sheet_row: true,
                aim: None,
            };
            let line = format!("- [{mark}] {ty}(ui): a row{gate} <!-- id:dm-{n} -->");
            let row = feed_row(&o, (1, line.as_str()), Vec::new(), today);
            assert_eq!(row.on_agent_board(), want == "1", "{l}");
            let t = totals_of(std::slice::from_ref(&row), &[]);
            assert_eq!(
                t.agent,
                usize::from(want == "1"),
                "Open counts the same: {l}"
            );
            n += 1;
        }
        assert!(n >= 8, "the fixture lost its rows");
    }

    // A human row held to a future `#at/` date is open work from its date: the feed lists it (the
    // Held chip) and no total counts it. An agent row held to one is on the board, scheduled.
    #[test]
    fn totals_leave_out_a_human_row_held_to_a_future_date_and_keep_an_agent_one() {
        let dir = sheet(
            "feed-held",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [ ] fix(ui): a human row #at/2026-11-20/0900 <!-- id:dm-1 -->\n\
             - [ ] fix(ui): a human row ready #at/2026-11-03/0900 <!-- id:dm-2 -->\n",
        );
        write_agent_sheet(
            &dir,
            "- [ ] fix(ui): an agent row #at/2026-11-20/0900 <!-- id:dm-3 -->\n\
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
        let t = totals_of(&rows, std::slice::from_ref(&proj));
        assert_eq!(
            (t.open, t.human, t.agent, t.doing),
            (4, 1, 3, 1),
            "dm-2 to dm-5: the held human row alone is out"
        );
        // Negative control: the date reached, the row counts again (the gate is read, never stored).
        let later = chrono::NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
        let (proj, rows) = feed_for_dir("bnb", "demo", &dir, later);
        assert!(rows.iter().all(|r| !r.held()));
        let t = totals_of(&rows, std::slice::from_ref(&proj));
        assert_eq!(
            (t.open, t.human),
            (5, 2),
            "every row counts once its date is here"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A project whose agent sheet has a row for each group, and a `## Waiting` with one row per owner.
    fn sorted_sheet() -> std::path::PathBuf {
        let dir = sheet(
            "feed-sorted",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] fix(ui): a human row <!-- id:dm-1 -->\n",
        );
        write_agent_sheet(
            &dir,
            "- [ ] fix(ui): dated and gated #at/2026-11-20/0900 #after/dm-6 <!-- id:dm-2 -->\n\
             - [ ] fix(ui): dated #at/2026-11-20/0900 #low <!-- id:dm-3 -->\n\
             - [/] fix(ui): started since the pass <!-- id:dm-4 -->\n\
             - [ ] fix(ui): filed since the pass <!-- id:dm-5 -->\n\
             - [ ] fix(ui): can start <!-- id:dm-6 -->\n",
        );
        let path = dir.join("README.md");
        let text = std::fs::read_to_string(&path).unwrap();
        let waiting = "## Waiting\n\
             - [ ] fix(ui): behind a cancelled question #ask/k1 #owner/agent <!-- id:dm-7 -->\n\
             - [ ] fix(ui): the human's, waiting #ask/k2 <!-- id:dm-8 -->\n\n## Tasks\n";
        std::fs::write(&path, text.replacen("## Tasks\n", waiting, 1)).unwrap();
        dir
    }

    // The count the bar, the hub and agent-web draw is made here, over the rows the OPEN tile lists.
    #[test]
    fn the_board_is_sorted_by_dispatchs_record_and_adds_up_to_its_open_rows() {
        let dir = sorted_sheet();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
        let (proj, mut rows) = feed_for_dir("bnb", "demo", &dir, today);
        let mut projects = [proj];
        let record: Record = serde_json::from_str(
            r#"{"as_of":100,"rows":[
                {"project":"demo","key":"dm-2","group":"on other work","reason":"row","on":"dm-6"},
                {"project":"demo","key":"dm-3","group":"on a date","reason":"date","on":"2026-11-20/0900"},
                {"project":"demo","key":"dm-4","group":"next","reason":"","on":""},
                {"project":"demo","key":"dm-6","group":"next","reason":"","on":""},
                {"project":"demo","key":"dm-7","group":"stuck","reason":"ask","on":"k1"}]}"#,
        )
        .unwrap();
        let b = sort(&mut rows, &mut projects, Ok(&record));
        assert_eq!(b.open, 6);
        assert_eq!(
            b.words().unwrap(),
            "1 working, 2 next, 0 on you, 1 on other work, 1 on a date, 1 stuck",
            "a row filed since the pass is next, one behind a cancelled question is stuck"
        );
        let t = totals_of(&rows, &projects);
        assert_eq!(
            (t.agent, t.human),
            (6, 1),
            "a waiting human row is in no count"
        );
        let sorted = b.sorted.unwrap();
        assert_eq!(
            sorted.groups().iter().map(|(_, n)| n).sum::<usize>(),
            t.agent,
            "the groups add up to the open rows, the waiting one among them"
        );
        assert_eq!(sorted.dates[0].title, "fix(ui): dated");
        let stuck = projects[0]
            .waiting
            .iter()
            .find(|r| r.id.as_deref() == Some("dm-7"));
        assert_eq!(stuck.unwrap().group.as_ref().unwrap().group, "stuck");
        let human = rows.iter().find(|r| r.owner == Some("human")).unwrap();
        assert_eq!(human.group, None, "a human row is in no group");
        // Negative control: no record to read is no count, never 0.
        let gone = sort(&mut rows, &mut projects, Err(&"not read".to_string()));
        assert_eq!((gone.open, gone.sorted), (6, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
