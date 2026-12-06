//! The feed's `doing` rows split by `run:`: a session works one now, or its queue item waits.

use super::*;

impl FeedRow {
    /// A `doing` row whose marker carries `run:MMDD`: a session is working it now. A `doing` row
    /// without it holds a queue item no session has started (or a stale one), so it waits. An
    /// open or closed row is never running, whatever its marker still says.
    pub(super) fn is_running(&self) -> bool {
        self.state == "doing" && md::marker_token(&self.raw, "run:").is_some()
    }
}

impl Totals {
    /// Fill `running` and `queued` over the rows `doing` counts (a task on the human, agent or
    /// playtest sheet, never an epic), and `agent_running` and `agent_queued` over the agent
    /// board, whose other rows are open and wait.
    pub(super) fn count_running(&mut self, rows: &[FeedRow]) {
        let doing = |r: &&FeedRow| {
            r.state == "doing"
                && r.r#type.as_deref() != Some("epic")
                && matches!(r.lane, "human" | "agent" | "playtest")
        };
        self.running = rows.iter().filter(doing).filter(|r| r.is_running()).count();
        self.queued = self.doing - self.running;
        let board = || {
            rows.iter()
                .filter(|r| r.on_agent_board() && r.state == "doing")
        };
        self.agent_running = board().filter(|r| r.is_running()).count();
        self.agent_queued = board().count() - self.agent_running;
        self.backlog =
            (self.agent.saturating_sub(self.agent_running)).saturating_sub(self.agent_queued);
    }
}

#[cfg(test)]
impl Totals {
    /// The totals with the per-profile split dropped, for a test that pins only the counts.
    pub(super) fn without_profiles(self) -> Totals {
        Totals {
            profiles: vec![],
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{sheet, write_agent_sheet};
    use super::super::*;

    // The per-org split counts by the totals' own rules, so its rows add up to `agent` and `human`.
    #[test]
    fn the_totals_split_agent_and_human_rows_per_profile() {
        let dir = sheet(
            "feed-profiles",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n- [ ] one\n- [x] closed\n",
        );
        write_agent_sheet(&dir, "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n- [ ] fix(fleet): a row <!-- id:dm-8 -->\n");
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
        let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
        let t = Totals::of(&rows, std::slice::from_ref(&proj));
        let want = ProfileTotal {
            profile: "bnb".into(),
            agent: 1,
            human: 1,
        };
        assert_eq!((t.agent, t.human, t.profiles), (1, 1, vec![want]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A `doing` row is running only with `run:` in its marker; without it a queue item holds the
    // row and nothing works it. The totals split `doing` that way, and the agent board's split
    // rides beside them so a bar can read running, queued and waiting apart.
    #[test]
    fn doing_rows_split_into_running_and_queued() {
        let dir = sheet(
            "feedrunning",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [/] human held by an item #low <!-- id:dm-1 -->\n",
        );
        write_agent_sheet(
            &dir,
            "# demo - agent board\nVersion: v0.3.0\n\n## Tasks\n\
             - [/] running now #high <!-- id:dm-2 run:1109 -->\n\
             - [/] running too #high <!-- id:dm-3 run:1110 -->\n\
             - [/] item queued #low <!-- id:dm-4 -->\n\
             - [ ] waiting #low <!-- id:dm-5 run:1109 -->\n\
             - [ ] waiting too #low <!-- id:dm-6 -->\n",
        );
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let (proj, rows) = feed_for_dir("bnb", "demo", &dir, today);
        let running: Vec<Option<&str>> = rows
            .iter()
            .filter(|r| r.is_running())
            .map(|r| r.id.as_deref())
            .collect();
        assert_eq!(
            running,
            [Some("dm-2"), Some("dm-3")],
            "an open row with a stale run: is not running"
        );
        let t = Totals::of(&rows, std::slice::from_ref(&proj));
        assert_eq!(
            (t.doing, t.running, t.queued),
            (4, 2, 2),
            "running and queued split doing"
        );
        assert_eq!(
            (t.agent, t.agent_running, t.agent_queued),
            (5, 2, 1),
            "the agent board: 2 running, 1 queued, 2 open rows waiting"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A human row an agent item has started is no wait on the human, so `human` (the bar's H)
    // leaves it out; the human's own `doing` row, with no `run:`, still counts.
    #[test]
    fn the_human_count_leaves_out_a_row_an_agent_item_runs() {
        let dir = sheet(
            "feedhumanheld",
            "# demo\nVersion: v0.3.0\n\n## Tasks\n\
             - [/] my own doing row #low <!-- id:dm-1 -->\n\
             - [/] an agent item runs it #low <!-- id:dm-2 run:1205 -->\n\
             - [ ] open row with a stale run: #low <!-- id:dm-3 run:1204 -->\n",
        );
        let lone = sheet(
            "feedhumanlone",
            "# solo\nVersion: v0.3.0\n\n## Tasks\n- [/] only an agent item #low <!-- id:so-1 run:1205 -->\n",
        );
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let (proj, mut rows) = feed_for_dir("bnb", "demo", &dir, today);
        let (solo, solo_rows) = feed_for_dir("home", "solo", &lone, today);
        rows.extend(solo_rows);
        let t = Totals::of(&rows, &[proj, solo]);
        assert_eq!(t.human, 2, "the run: row waits on no one; an open row does");
        let by: Vec<(&str, usize)> = t
            .profiles
            .iter()
            .map(|p| (p.profile.as_str(), p.human))
            .collect();
        assert_eq!(
            by,
            [("bnb", 2), ("home", 0)],
            "an org of running rows keeps its entry"
        );
        assert_eq!(
            (t.open, t.doing, t.running),
            (4, 3, 2),
            "the all-lane counts keep it"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&lone);
    }
}
