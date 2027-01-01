//! The agent rows' groups on a machine dispatch does not run on. notes joins the feed to this
//! machine's own dispatch record, which only the lease holder writes; anywhere else the groups are
//! the ones the holder publishes with its `hub projects --json`.

use agent_core::board_count::{count, place, BoardCount, Counted, Entry, Record};
use agent_core::board_feed::tiers;

use super::{Feed, Row};
use crate::holder;
use crate::session_actions::Runner;

/// The group of each open agent row, for the holder to publish.
pub fn entries(f: &Feed) -> Vec<Entry> {
    f.rows
        .iter()
        .filter_map(|r| {
            Some(Entry {
                project: r.wire.project.clone()?,
                key: r.wire.id.clone()?,
                group: r.wire.group.clone()?,
            })
        })
        .collect()
}

/// The two parts of the holder's `Projects` read here. Only these: the two hubs are rebuilt at
/// different times, so a field another table gained must not blank the groups.
#[derive(serde::Deserialize)]
struct Sent {
    #[serde(default)]
    board: Option<BoardCount>,
    #[serde(default)]
    board_rows: Vec<Entry>,
}

/// The groups a `summary/projects` document carries, while they are the board's as of now.
fn sent(run: &dyn Runner, broker: Result<String, String>, now: i64) -> Result<Record, String> {
    let doc = holder::sent(run, &broker?, holder::PROJECTS)?;
    let p: Sent = serde_json::from_value(doc).map_err(|e| e.to_string())?;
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
        let (project, id) = (r.wire.project.as_deref(), r.wire.id.as_deref());
        let (project, id) = (project.unwrap_or_default(), id.unwrap_or_default());
        r.wire.group = place(r.wire.state == "doing", project, id, Some(&by));
    }
    let board = f.rows.iter().filter(|r| r.on_agent_board());
    totals.board = Some(count(
        board.map(|r| Counted {
            project: r.wire.project.as_deref().unwrap_or_default(),
            id: r.wire.id.as_deref().unwrap_or_default(),
            text: &r.wire.text,
            group: r.wire.group.as_ref(),
        }),
        Ok(record.as_of),
    ));
    recount(f);
}

/// Open again, in the total, each org and each project, as notes counts it once its rows have groups.
fn recount(f: &mut Feed) {
    let open = |profile: &str, project: Option<&str>| {
        let own = |r: &&Row| {
            r.wire.profile == profile && (project.is_none() || r.wire.project.as_deref() == project)
        };
        f.rows.iter().filter(own).filter(|r| r.unstarted()).count()
    };
    for p in &mut f.projects {
        p.agent_open = open(&p.profile, Some(&p.project));
        let epics = (p.epic_open, p.epic_backlog);
        p.tiers = Some(tiers(p.sprint.unwrap_or_default(), p.agent_open, epics));
    }
    if let Some(t) = &mut f.totals {
        for o in &mut t.profiles {
            o.agent = open(&o.profile, None);
        }
        t.agent = t.board.as_ref().map_or(t.agent, |b| b.open);
        // notes counted the rows of an off project as open, having no groups to know them by
        let off = t
            .board
            .as_ref()
            .and_then(|b| b.sorted.as_ref())
            .map_or(0, |s| s.off);
        t.open = t.open.saturating_sub(off);
        f.tiers = Some(tiers(t.sprint, t.agent, (t.epic_open, t.epic_backlog)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::Projects;
    use agent_core::board_count::{ON_HUMAN, STARTED, STUCK, UNSORTED};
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

    /// Four open agent rows, one doing and one in Waiting, and a human row, with `why` in place of
    /// their groups.
    fn unsorted() -> Feed {
        serde_json::from_value(json!({
            "totals": {"board": {"open": 4, "why": "no record here"}},
            "projects": [{"project": "ar"}],
            "rows": [
                {"project": "ar", "id": "ar-1", "owner": "agent", "state": "open", "text": "one #size/s"},
                {"project": "ar", "id": "ar-2", "owner": "agent", "state": "open", "text": "two"},
                {"project": "ar", "id": "ar-3", "owner": "agent", "state": "doing", "text": "three"},
                {"project": "ar", "id": "ar-4", "owner": "human", "state": "open", "text": "four"},
                {"project": "ar", "id": "ar-5", "owner": "agent", "state": "open", "section": "waiting", "text": "five"}],
        }))
        .unwrap()
    }

    /// The holder's document: what `hub projects --json` prints of a feed whose rows are sorted.
    fn holder(as_of: i64) -> String {
        let mut f = unsorted();
        for r in &mut f.rows {
            r.wire.group = match r.wire.id.as_deref() {
                Some("ar-1") => Some(group(ON_HUMAN, "ask")),
                Some("ar-3") => Some(group(STARTED, "")),
                Some("ar-5") => Some(group(STUCK, "gate")),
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
            (p.board_rows.iter().map(|e| e.key.as_str())).collect::<Vec<_>>(),
            ["ar-1", "ar-3", "ar-5"],
            "every row with a group, those in Waiting too"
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
        let project = &f.projects[0];
        assert_eq!(
            (project.agent_open, project.tiers.as_deref()),
            (3, Some("Open 3 | Release epics 0 | Epic backlog 0")),
            "a project's Open is counted by the same groups"
        );
        let board = f.totals.unwrap().board.unwrap();
        assert_eq!(
            board.words().as_deref(),
            Some("0 next, 0 planned, 0 scheduled, 1 human, 1 stuck, 1 unsorted, 1 started")
        );
        assert_eq!((board.open, board.why), (3, None), "ar-3 is started");
        let groups: Vec<_> = (f.rows.iter())
            .map(|r| r.wire.group.as_ref().map(|g| g.group.as_str()))
            .collect();
        assert_eq!(
            groups,
            [
                Some(ON_HUMAN),
                Some(UNSORTED),
                Some(STARTED),
                None,
                Some(STUCK)
            ]
        );
    }

    #[test]
    fn an_old_or_missing_holder_document_leaves_the_groups_unknown_and_says_why() {
        for (sent, why) in [
            (holder(NOW - 7200), "2h"),
            (String::new(), "no summary/projects on broker.test:1883"),
            (
                "agents/w/summary/projects {\"as_of\": 1, \"errors\": [], \"cards\": [{\"slug\": \"a card with no counts\"}]}".into(),
                "its hub is older",
            ),
        ] {
            let (f, _) = filled(unsorted(), 1, sent);
            let board = f.totals.unwrap().board.unwrap();
            assert_eq!((board.open, &board.sorted), (4, &None));
            let said = board.why.unwrap();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn a_card_of_another_version_does_not_blank_the_groups() {
        let doc =
            holder(NOW - 60).replacen("\"cards\":[]", "\"cards\":[{\"slug\":\"no counts\"}]", 1);
        assert!(doc.contains("no counts"));
        let (f, _) = filled(unsorted(), 1, doc);
        let board = f.totals.unwrap().board.unwrap();
        assert_eq!((board.sorted.is_some(), board.why), (true, None));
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
