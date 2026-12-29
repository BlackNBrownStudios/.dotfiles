//! The agent rows' groups on a machine dispatch does not run on. notes joins the feed to this
//! machine's own dispatch record, which only the lease holder writes; anywhere else the groups are
//! the ones the holder publishes with its `hub projects --json`.

use agent_core::board_count::{
    count, place, BoardCount, Counted, Entry, Record, BLOCKED, READY, SCHEDULED,
};

use super::Feed;
use crate::holder;
use crate::projects::Projects;
use crate::session_actions::Runner;

/// The groups dispatch gave the rows that are not started, for the holder to publish.
pub fn entries(f: &Feed) -> Vec<Entry> {
    let sorted = |g: &str| matches!(g, READY | BLOCKED | SCHEDULED);
    f.rows
        .iter()
        .filter_map(|r| {
            let group = r.group.clone().filter(|g| sorted(&g.group))?;
            Some(Entry {
                project: r.project.clone()?,
                key: r.id.clone()?,
                group,
            })
        })
        .collect()
}

/// The groups a `summary/projects` document carries, while they are the board's as of now.
fn sent(run: &dyn Runner, broker: Result<String, String>, now: i64) -> Result<Record, String> {
    let doc = holder::sent(run, &broker?, holder::PROJECTS)?;
    let p: Projects = serde_json::from_value(doc).map_err(|e| e.to_string())?;
    let board = p.board.ok_or("it counts no groups: its hub is older")?;
    let sorted = board.sorted.ok_or(board.why.unwrap_or_default())?;
    Record {
        as_of: sorted.as_of,
        rows: p.board_rows,
    }
    .fresh(now)
}

/// Place and count the feed's agent rows by the holder's groups, when notes could not and another
/// machine holds the lease. A failed read leaves them uncounted and says why.
pub(super) fn fill(
    f: &mut Feed,
    run: &dyn Runner,
    broker: impl FnOnce() -> Result<String, String>,
    now: i64,
) {
    let unsorted = |b: Option<&BoardCount>| b.is_none_or(|b| b.sorted.is_none());
    let Some(totals) = (f.totals.as_mut()).filter(|t| unsorted(t.board.as_ref())) else {
        return;
    };
    if !holder::elsewhere(run) {
        return;
    }
    let record = match sent(run, broker(), now) {
        Ok(r) => r,
        Err(e) => {
            if let Some(b) = &mut totals.board {
                b.why = Some(format!("the dispatch machine's groups were not read: {e}"));
            }
            return;
        }
    };
    let by = record.by_row();
    for r in f.rows.iter_mut().filter(|r| r.on_agent_board()) {
        let (project, id) = (r.project.as_deref(), r.id.as_deref());
        let (project, id) = (project.unwrap_or_default(), id.unwrap_or_default());
        r.group = place(r.state == "doing", project, id, Some(&by));
    }
    let board = f.rows.iter().filter(|r| r.on_agent_board());
    totals.board = Some(count(
        board.map(|r| Counted {
            project: r.project.as_deref().unwrap_or_default(),
            id: r.id.as_deref().unwrap_or_default(),
            text: &r.row_text,
            group: r.group.as_ref(),
        }),
        Ok(record.as_of),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    const NOW: i64 = 1_798_000_000;

    /// `fleet-lease held` exits `held`; `mosquitto_sub` prints `sent`.
    struct Machine {
        held: i32,
        sent: String,
        ran: RefCell<Vec<String>>,
    }

    impl Runner for Machine {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            Err(format!("not a read: {argv:?}"))
        }
        fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
            self.ran.borrow_mut().push(argv[0].clone());
            Ok(match argv[0].as_str() {
                "fleet-lease" => (self.held, String::new()),
                _ => (27, self.sent.clone()),
            })
        }
    }

    /// Three open agent rows, one doing, and a human row, with `why` in place of their groups.
    fn unsorted() -> Feed {
        serde_json::from_value(json!({
            "totals": {"board": {"started": 1, "not_started": 2, "why": "no record here"}},
            "rows": [
                {"project": "ar", "id": "ar-1", "owner": "agent", "state": "open", "text": "one #size/s"},
                {"project": "ar", "id": "ar-2", "owner": "agent", "state": "open", "text": "two"},
                {"project": "ar", "id": "ar-3", "owner": "agent", "state": "doing", "text": "three"},
                {"project": "ar", "id": "ar-4", "owner": "human", "state": "open", "text": "four"}],
        }))
        .unwrap()
    }

    /// The holder's document: what `hub projects --json` prints of a feed whose rows are sorted.
    fn holder(as_of: i64) -> String {
        let mut f = unsorted();
        for r in &mut f.rows {
            r.group = match r.id.as_deref() {
                Some("ar-1") => Some(group(BLOCKED, "ask")),
                Some("ar-3") => Some(group("started", "")),
                _ => None,
            };
        }
        f.totals.as_mut().unwrap().board.as_mut().unwrap().sorted =
            Some(agent_core::board_count::Sorted {
                as_of,
                ..Default::default()
            });
        let mut p = Projects::default();
        p.set_board(Some(&f));
        assert_eq!(
            p.board_rows.len(),
            1,
            "a started or unsorted row is not sent"
        );
        let mut doc = serde_json::to_value(&p).unwrap();
        doc["as_of"] = json!(as_of);
        format!("agents/worker/summary/projects {doc}")
    }

    fn group(group: &str, reason: &str) -> super::super::RowGroup {
        super::super::RowGroup {
            group: group.into(),
            reason: reason.into(),
            on: String::new(),
        }
    }

    fn filled(mut f: Feed, held: i32, sent: String) -> (Feed, Vec<String>) {
        let run = Machine {
            held,
            sent,
            ran: RefCell::default(),
        };
        fill(&mut f, &run, || Ok("broker.test:1883".into()), NOW);
        (f, run.ran.into_inner())
    }

    #[test]
    fn a_machine_with_no_record_reads_the_holders_groups() {
        let (f, _) = filled(unsorted(), 1, holder(NOW - 60));
        let board = f.totals.unwrap().board.unwrap();
        assert_eq!(
            board.words().as_deref(),
            Some("0 ready, 1 blocked, 0 scheduled, 1 not sorted yet")
        );
        assert_eq!((board.started, board.open(), board.why), (1, 3, None));
        let groups: Vec<_> = (f.rows.iter())
            .map(|r| r.group.as_ref().map(|g| g.group.as_str()))
            .collect();
        assert_eq!(
            groups,
            [Some(BLOCKED), Some("unsorted"), Some("started"), None]
        );
    }

    #[test]
    fn an_old_or_missing_holder_document_leaves_the_groups_unknown_and_says_why() {
        for (sent, why) in [
            (holder(NOW - 7200), "2h"),
            (String::new(), "no summary/projects on broker.test:1883"),
            (
                "agents/w/summary/projects {\"as_of\": 1, \"errors\": [], \"cards\": [], \"unlinked\": [], \"board_profiles\": []}".into(),
                "its hub is older",
            ),
        ] {
            let (f, _) = filled(unsorted(), 1, sent);
            let board = f.totals.unwrap().board.unwrap();
            assert_eq!((board.not_started, &board.sorted), (2, &None));
            let said = board.why.unwrap();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn the_holder_and_a_sorted_feed_never_ask_the_broker() {
        let (f, ran) = filled(unsorted(), 0, holder(NOW));
        assert_eq!(ran, ["fleet-lease"]);
        assert_eq!(
            f.totals.unwrap().board.unwrap().why.as_deref(),
            Some("no record here")
        );
        let mut sorted = unsorted();
        sorted
            .totals
            .as_mut()
            .unwrap()
            .board
            .as_mut()
            .unwrap()
            .sorted = Some(Default::default());
        assert_eq!(filled(sorted, 1, holder(NOW)).1, Vec::<String>::new());
    }
}
