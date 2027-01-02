use super::*;
use agent_core::board_count::{GROUPS, NEXT, OFF_BOARD, PLANNED, SCHEDULED, STARTED, STUCK};

/// A line of the shared fixture as the feed carries it.
fn fixture_row(owner: &str, state: &str, ty: &str, gate: &str) -> Row {
    // The feed as notes-cli writes it: an epic's section is `epics`, and a gate is labelled
    // only on a row still open or started.
    let section = match (ty, state) {
        (_, "done") => "done",
        ("epic", _) => "epics",
        _ => "board",
    };
    Row::from(board_feed::Row {
        owner: Some(owner.into()),
        state: state.into(),
        r#type: Some(ty.into()),
        section: Some(section.into()),
        held_until: (gate.starts_with("at/") && state != "done").then(|| "2099-12-31T00:00".into()),
        parked: gate.starts_with("hold/row-") && state == "open",
        // notes places a row its sheet marks doing with no record at all.
        group: agent_core::board_count::place(state == "doing", "ar", "ar-1", None),
        ..Default::default()
    })
}

// The `open` chip is the tiers line's Open: notes-cli counts it (`board::FeedRow::on_agent_board`)
// and this crate cannot link that one, so both suites read one table and pin their rule to it.
#[test]
fn the_open_chip_matches_the_shared_agent_board_fixture() {
    use crate::table::View;
    let mut n = 0;
    let rows = include_str!("../../../../../tests/fixtures/agent-board.tsv")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    for l in rows {
        let [owner, state, ty, gate, want] = l.split('\t').collect::<Vec<_>>()[..] else {
            panic!("five columns: {l}")
        };
        let row = fixture_row(owner, state, ty, gate);
        let on = View::new::<Row>("", OPEN_ROWS, "", "").apply(std::slice::from_ref(&row));
        let open = want == "1" && state != "doing";
        assert_eq!(row.on_agent_board(), want == "1", "{l}");
        assert_eq!(
            on.len(),
            usize::from(open),
            "a row started is not open: {l}"
        );
        // The Board stage lists the open rows no session is on: an open row is there exactly
        // when the chip lists it. A row being worked is running's.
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
        // A session is on it and the sheet still says open: running's, not the Board stage's.
        let begun = Row {
            wire: board_feed::Row {
                group: Some(RowGroup {
                    group: STARTED.into(),
                    ..RowGroup::default()
                }),
                ..listed.wire
            },
            ..listed
        };
        let still = View::new::<Row>(&q, "", "", "").apply(std::slice::from_ref(&begun));
        assert_eq!(still.len(), 0, "working: {l}");
        n += 1;
    }
    assert!(n >= 8, "the fixture lost its rows");
}

/// An open row no pass has placed.
fn sheet_row(owner: &str) -> Row {
    Row::from(board_feed::Row {
        owner: Some(owner.into()),
        sheet: "/lab/ar/tasks.md".into(),
        state: "open".into(),
        ..Default::default()
    })
}

/// `row` with its feed fields changed by `set`.
fn with_wire(mut row: Row, set: impl FnOnce(&mut board_feed::Row)) -> Row {
    set(&mut row.wire);
    row
}

/// An open agent row dispatch put in `group`, for `reason` over `on`.
fn grouped(group: &str, reason: &str, on: &str) -> Row {
    with_wire(sheet_row("agent"), |w| {
        w.group = Some(RowGroup {
            group: group.into(),
            reason: reason.into(),
            on: on.into(),
        });
    })
}

#[test]
fn each_group_s_chip_lists_the_rows_its_count_shows_and_each_row_says_why() {
    use crate::table::{Row as _, Val, View};
    let rows = vec![
        grouped(NEXT, "", ""),
        grouped(PLANNED, "row", "ar-12"),
        // Held by an answer: planned like a row behind other work, and its WHEN opens the ask.
        grouped(PLANNED, "ask", "a1, a2"),
        grouped(SCHEDULED, "date", "2026-12-31/0900"),
        grouped(STARTED, "", ""),
        // Held in its sheet's `## Waiting`: open work like the rest.
        with_wire(grouped(STUCK, "gate", "ask/ab12"), |w| {
            w.section = Some(WAITING.into());
        }),
        // A group on a human's row, a closed row or an epic counts nowhere, as in the total.
        with_wire(grouped(PLANNED, "row", "ar-12"), |w| {
            w.owner = Some("human".into());
        }),
        with_wire(grouped(NEXT, "", ""), |w| {
            w.state = "done".into();
        }),
        with_wire(grouped(NEXT, "", ""), |w| {
            w.section = Some("epics".into());
        }),
        // Its project is off: on its own chip, and in no open count.
        grouped(OFF_BOARD, "off", ""),
    ];
    assert!(!rows[9].on_board() && rows[1].on_board());
    let chips = View::new::<Row>("", "", "", "").states(&rows);
    for (chip, n) in [
        (NEXT, 1),
        (PLANNED, 2),
        (STUCK, 1),
        (SCHEDULED, 1),
        (STARTED, 1),
        (OFF_BOARD, 1),
        (OPEN_ROWS, 5),
    ] {
        let counted = chips.iter().find(|c| c.state == chip).map(|c| c.n);
        let listed = View::new::<Row>("", chip, "", "").apply(&rows);
        assert_eq!((counted, listed.len()), (Some(n), n), "{chip}");
        let says = |r: &&Row| r.val("state") == Val::Text(chip.into());
        assert!(chip == OPEN_ROWS || listed.iter().all(says), "{chip}");
    }
    let when: Vec<String> = rows[..6].iter().map(Row::when).collect();
    assert_eq!(
        when,
        [
            "",
            "waiting on another row: ar-12",
            "waiting on your answer: a1, a2",
            "starts 12-31 09:00",
            "",
            "on a gate that never clears: ask/ab12"
        ]
    );
    use crate::links::{Kind, Link};
    let opens: Vec<Option<Link>> = rows.iter().map(|r| r.link("when")).collect();
    assert_eq!(opens[2], Some(Link::to(Kind::Ask, "a1")));
    assert!(opens.iter().enumerate().all(|(i, l)| i == 2 || l.is_none()));
}

#[test]
fn a_group_dispatch_could_not_give_has_no_chip_and_says_why_but_a_true_0_shows() {
    use crate::table::View;
    let chips = |rows: &[Row]| {
        let all = View::new::<Row>("", "", "", "").states(rows);
        (all.iter().map(|c| c.state.to_string()))
            .filter(|c| GROUPS.contains(&c.as_str()))
            .count()
    };
    assert_eq!(chips(&[sheet_row("agent")]), 0, "no record: never a 0");
    assert_eq!(chips(&[grouped(STARTED, "", "")]), GROUPS.len());
    let mixed = [grouped(NEXT, "", ""), sheet_row("agent")];
    assert_eq!(chips(&mixed), 0, "counts that leave a row out");
    assert_eq!(chips(&[sheet_row("human")]), GROUPS.len());
    let mut no_row = sheet_row("agent");
    no_row.wire.sheet = String::new();

    let begun = grouped(STARTED, "", "");
    assert_eq!(
        chips(&[begun, no_row]),
        GROUPS.len(),
        "a queue item with no row"
    );

    let feed = |board: serde_json::Value| -> Feed {
        serde_json::from_value(serde_json::json!({
            "errors": ["the stats: no file"],
            "totals": {"board": board},
        }))
        .unwrap()
    };
    let says = |f: Feed| -> Vec<String> { f.unread().iter().map(|e| e.full().into()).collect() };
    let stats = "no forecast or queue state: the stats: no file";
    let why = "the groups are not counted: the record is 70 minutes old";
    assert_eq!(
        says(feed(
            serde_json::json!({"why": "the record is 70 minutes old"})
        )),
        [stats, why]
    );
    let sorted = serde_json::json!({"next": 1, "planned": 0, "scheduled": 0, "stuck": 0, "started": 0, "off": 0});
    assert_eq!(says(feed(serde_json::json!({ "sorted": sorted }))), [stats]);
}

#[test]
fn a_row_in_waiting_is_in_open_when_an_agent_does_it_and_is_the_human_s_later_when_not() {
    use crate::table::View;
    let waiting = |owner: &str| {
        with_wire(sheet_row(owner), |w| {
            w.section = Some(WAITING.into());
        })
    };
    let rows = [
        waiting("agent"),
        waiting("human"),
        sheet_row("agent"),
        sheet_row("human"),
    ];
    let n = |chip: &str| View::new::<Row>("", chip, "", "").apply(&rows).len();
    assert_eq!((n(OPEN_ROWS), n("mine")), (2, 1));
    assert!(rows[1].held() && !rows[0].held());
}

// A split request says where its work went, as `ar-3014` under `bk-315` does.
#[test]
fn a_split_row_names_each_open_row_under_it_and_what_that_waits_on() {
    let row = |id: &str, tags: &[&str], g: Row| Row {
        wire: board_feed::Row {
            id: Some(id.into()),
            project: Some("binks".into()),
            profile: "bnb".into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..g.wire
        },
        ..g
    };
    let mut f = Feed {
        rows: vec![
            row("ar-3014", &[], grouped(PLANNED, "child", "")),
            row("bk-315", &["of/ar-3014"], grouped(PLANNED, "ask", "wf0AXZ")),
            row("bk-316", &["of/AR-3014"], grouped(STARTED, "", "")),
            // a closed row under it is not where its work is
            with_wire(row("bk-317", &["of/ar-3014"], grouped(NEXT, "", "")), |w| {
                w.state = "done".into();
            }),
            // another profile's row with the same parent id is not under it
            with_wire(row("hm-1", &["of/ar-3014"], grouped(NEXT, "", "")), |w| {
                w.profile = "home".into();
            }),
            // a row waiting on another row is no split, whatever hangs under it
            row("ar-9", &[], grouped(PLANNED, "row", "ar-12")),
            row("ar-10", &["of/ar-9"], grouped(NEXT, "", "")),
        ],
        ..Feed::default()
    };
    f.split_waits();
    assert_eq!(
        f.rows[0].when(),
        "closing with child rows: bk-315 waiting on your answer: wf0AXZ; bk-316 started"
    );
    assert_eq!(f.rows[5].when(), "waiting on another row: ar-12");
    assert!(f.rows[5].under.is_empty());
    // negative control: with nothing open under it, the row says only its reason
    f.rows.truncate(1);
    f.split_waits();
    assert_eq!(f.rows[0].when(), "closing with child rows");
}

/// Home over two sessions waiting, an ask and a red main, every one of them in project `repo`.
fn home_waiting() -> crate::home::Home {
    const NOW: i64 = 1_793_900_000;
    let state = serde_json::json!({
        "generated_epoch": NOW,
        "sessions": [
            {"target": "lab/repo-agent-1:1", "session_id": "sid-1", "bucket": "NEEDS", "asks": 1,
             "idle_min": 5, "cwd": "/w/repo", "project": "repo"},
            {"target": "lab/repo-agent-3:1", "bucket": "NEEDS", "asks": 0, "idle_min": 3,
             "cwd": "/w/repo", "project": "repo", "reason": "waiting on a prompt or permission"},
        ],
        "asks": [{"id": "Ab1", "project": "repo", "question": {"role": "note", "text": "Which one?"},
                  "session": "repo-agent-1", "claude_session": "sid-1", "created": NOW - 60}],
        "main": [{"repo": "repo", "reason": "repo red: Tests"}],
    });
    crate::home::build(Some(&state), None, None, None, NOW)
}

#[test]
fn the_human_chip_counts_and_lists_home_s_needs_you_and_no_other_chip_does() {
    use crate::table::{Row as _, View};
    let home = home_waiting();
    assert!(home.waiting().count >= 2, "{:?}", home.needs);
    let feed = Feed {
        projects: vec![Project {
            project: "repo".into(),
            profile: "personal".into(),
            ..Default::default()
        }],
        rows: vec![
            grouped(NEXT, "", ""),
            // Its ask is one of Home's needs, so the row is planned and never counts there twice.
            grouped(PLANNED, "ask", "ab1"),
            // A human's sheet row Home does not list is not counted either.
            sheet_row("human"),
        ],
        ..Default::default()
    };
    let needs = needs::rows(&home.needs, &feed);
    let board = |needs: &[Row], scope| -> Vec<Row> {
        feed.board_with(needs, scope).into_iter().cloned().collect()
    };
    let (with, without) = (board(&needs, None), board(&[], None));
    let chips = |rows: &[Row]| View::new::<Row>("", "", "", "").states(rows);
    let n = |rows: &[Row], chip: &str| {
        (chips(rows).iter().find(|c| c.state == chip)).map_or(0, |c| c.n)
    };
    assert_eq!(n(&with, needs::ON_YOU), home.waiting().count);
    assert_eq!(n(&without, needs::ON_YOU), 0);
    for c in chips(&with).iter().filter(|c| c.state != needs::ON_YOU) {
        assert_eq!(c.n, n(&without, &c.state), "{} counts a need", c.state);
    }
    let listed = View::new::<Row>("", needs::ON_YOU, "", "").apply(&with);
    let mut keys: Vec<String> = (listed.iter())
        .map(|r| r.need.as_ref().unwrap().key.clone())
        .collect();
    let mut want: Vec<String> = home.needs.iter().map(|n| n.key()).collect();
    keys.sort();
    want.sort();
    assert_eq!(keys, want);
    // Each opens where it is answered and takes no write.
    for (r, n) in needs.iter().zip(&home.needs) {
        assert_eq!(r.link("id"), Some(n.link()));
        assert!(r.actions().is_empty());
    }
    // One project's board shows what waits there, and another's nothing.
    assert_eq!(
        n(&board(&needs, Some(("personal", "repo"))), needs::ON_YOU),
        home.needs.iter().filter(|n| n.project == "repo").count()
    );
    assert_eq!(
        n(&board(&needs, Some(("personal", "other"))), needs::ON_YOU),
        0
    );
}

#[test]
fn ticking_a_need_never_ticks_the_board_row_of_the_same_id() {
    use crate::table::Row as _;
    let home = home_waiting();
    let needs = needs::rows(&home.needs, &Feed::default());
    assert!(!needs.is_empty());
    for (r, n) in needs.iter().zip(&home.needs) {
        let mut task = r.clone();
        task.need = None;
        assert_eq!(r.pick_key(), n.key());
        assert_ne!(r.pick_key(), task.pick_key());
    }
}

#[test]
fn a_human_chip_short_of_home_says_why() {
    let mut home = home_waiting();
    home.errors.clear();
    let feed = Feed::default();
    let whole = needs::Listed::of(Ok(&home), &feed);
    assert_eq!((whole.rows.len(), whole.unread), (home.needs.len(), None));
    home.errors = vec![Shown::note("asks: not readable")];
    let short = needs::Listed::of(Ok(&home), &feed);
    assert_eq!(short.rows.len(), home.needs.len());
    let why = short.unread.unwrap();
    assert!(
        why.full().contains("may be short: asks: not readable"),
        "{why:?}"
    );
    let none = needs::Listed::of(Err("timed out"), &feed);
    assert!(none.rows.is_empty());
    // Nothing waiting is a 0 on the chip, in its place; a Home not read, or read in part, is no number.
    home.errors.clear();
    home.needs.clear();
    let drawn = |l: &needs::Listed| -> Vec<(String, usize)> {
        let chips = crate::table::View::new::<Row>("", "", "", "").states::<Row>(&[]);
        (l.chips(chips).into_iter())
            .map(|c| (c.state.into_owned(), c.n))
            .collect()
    };
    let zero = drawn(&needs::Listed::of(Ok(&home), &feed));
    let at = zero.iter().position(|c| c.0 == needs::ON_YOU).unwrap();
    assert_eq!((zero[at].1, zero[at + 1].0.as_str()), (0, "epics"));
    home.errors = vec![Shown::note("asks: not readable")];
    for l in [&none, &needs::Listed::of(Ok(&home), &feed)] {
        assert!(drawn(l).iter().all(|c| c.0 != needs::ON_YOU));
    }
    assert!(none
        .unread
        .unwrap()
        .full()
        .contains("was not read: timed out"));
}
