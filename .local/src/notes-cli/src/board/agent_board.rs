//! [`FeedRow::on_agent_board`]: the rows the tiers line's Today counts, the hub's AGENTS chip.

use super::FeedRow;

impl FeedRow {
    /// Open, and its `#at/` gate is still ahead ([`crate::at_gate::feed_label`]): dispatch cannot
    /// start it before then, so no count or Today list carries it until its date. A started row is
    /// never held. The one place the feed decides it; hub-core reads it as `tasks::Row::held`.
    pub(super) fn held(&self) -> bool {
        self.state == "open" && self.held_until.is_some()
    }

    /// On the agent board the tiers line's Today counts: an agent-lane row, open or doing, never
    /// an epic (a row the sweep lays out in `epics`), and never held, an open row whose `#at/`
    /// gate is still ahead ([`crate::at_gate::feed_label`]), since dispatch cannot start it, nor parked
    /// (`parked`: a skip dispatch holds by rule, or the human's `#hold/row-<id>`), which cannot move. The
    /// hub's AGENTS chip lists the same rows (hub-core `tasks::Row::in_state("agents")`); hub-core
    /// cannot link this crate, so `tests/fixtures/agent-board.tsv` pins both rules to one table.
    pub(super) fn on_agent_board(&self) -> bool {
        self.lane == "agent"
            && self.state != "done"
            && self.section != Some("epics")
            && !self.held()
            && !self.parked
    }

    /// Counted in the feed's `totals.open`: a human-lane row that is open or doing, never an
    /// epic nor held, or an agent-lane row [`Self::on_agent_board`] passes, so `open` is
    /// `agent + human` by these two rules and no row is in one count and not the other.
    pub(super) fn on_board(&self) -> bool {
        match self.lane {
            "human" => {
                self.state != "done" && self.r#type.as_deref() != Some("epic") && !self.held()
            }
            "agent" => self.on_agent_board(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sheet, write_agent_sheet};
    use super::super::*;

    // Today is the AGENTS chip's count: hub-core cannot link this crate, so both suites read one
    // table (`tests/fixtures/agent-board.tsv`) and pin their rule to it.
    #[test]
    fn on_agent_board_matches_the_shared_agent_board_fixture() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let sheet = std::path::Path::new("agent/README.md");
        let mut n = 0;
        let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
        for l in rows {
            let [lane, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
                panic!("five columns: {l}")
            };
            let lane = match lane {
                "agent" => "agent",
                "human" => "human",
                _ => panic!("lane: {l}"),
            };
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
                lane,
                version: Some("v0.3.0"),
                sheet,
                sheet_row: true,
                aim: None,
            };
            let line = format!("- [{mark}] {ty}(ui): a row{gate} <!-- id:dm-{n} -->");
            let row = feed_row(&o, (1, line.as_str()), Vec::new(), today);
            assert_eq!(row.on_agent_board(), want == "1", "{l}");
            let t = Totals::of(std::slice::from_ref(&row), &[]);
            assert_eq!(
                t.agent,
                usize::from(want == "1"),
                "Today counts the same: {l}"
            );
            n += 1;
        }
        assert!(n >= 8, "the fixture lost its rows");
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
}
