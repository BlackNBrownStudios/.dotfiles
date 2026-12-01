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
}

#[cfg(test)]
mod tests {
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
                "playtest" => "playtest",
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
                version: (lane != "playtest").then_some("v0.3.0"),
                game: (lane == "playtest").then_some("Arena"),
                sheet,
                sheet_row: lane != "playtest",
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
}
