use super::*;

// The AGENTS chip is the tiers line's Today: notes-cli counts it (`board::FeedRow::on_agent_board`)
// and this crate cannot link that one, so both suites read one table and pin their rule to it.
#[test]
fn the_agents_chip_matches_the_shared_agent_board_fixture() {
    use crate::table::View;
    let mut n = 0;
    let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    for l in rows {
        let [owner, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
            panic!("five columns: {l}")
        };
        // The feed as notes-cli writes it: an epic's section is `epics`, and a gate is labelled
        // only on a row still open or started.
        let section = match (ty, state) {
            (_, "done") => "done",
            ("epic", _) => "epics",
            _ => "board",
        };
        let row = Row {
            owner: Some(owner.into()),
            state: state.into(),
            r#type: Some(ty.into()),
            section_id: Some(section.into()),
            held_until: (gate.starts_with("at/") && state != "done")
                .then(|| "2099-12-31T00:00".into()),
            parked: gate.starts_with("hold/row-") && state == "open",
            ..Row::default()
        };
        let on = View::new::<Row>("", "agents", "", "").apply(std::slice::from_ref(&row));
        assert_eq!(on.len(), usize::from(want == "1"), "{l}");
        // The Flow backlog is `totals.board.not_started`: the open rows no item picked up, so
        // an open row counts there exactly when the chip counts it. A started row is running's.
        let listed = Row {
            stage: if state == "done" { "done" } else { "backlog" }.into(),
            ..row.clone()
        };
        let q = preset("backlog", "2026-12-08").unwrap();
        let backlog = View::new::<Row>(&q, "", "", "").apply(std::slice::from_ref(&listed));
        assert_eq!(
            backlog.len(),
            usize::from(want == "1" && state == "open"),
            "backlog: {l}"
        );
        // Dispatch started it and the sheet still says open: in no count of rows to start.
        let begun = Row {
            group: Some(RowGroup {
                group: STARTED.into(),
                ..RowGroup::default()
            }),
            ..listed
        };
        let still = View::new::<Row>(&q, "", "", "").apply(std::slice::from_ref(&begun));
        assert_eq!(still.len(), 0, "started: {l}");
        n += 1;
    }
    assert!(n >= 8, "the fixture lost its rows");
}
