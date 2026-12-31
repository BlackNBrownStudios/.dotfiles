use super::*;

/// The board's count with `next` rows that can start, 5 planned, 2 scheduled, 4 on the human and
/// `stuck` stuck.
fn board_of(next: usize, stuck: usize) -> agent_core::board_count::BoardCount {
    agent_core::board_count::BoardCount {
        open: next + 5 + 2 + 4 + stuck,
        sorted: Some(agent_core::board_count::Sorted {
            next,
            planned: 5,
            scheduled: 2,
            human: 4,
            stuck,
            ..Default::default()
        }),
        why: None,
    }
}

/// The card's first row: what an unread count says for itself.
fn why(c: &Card) -> (&str, Level) {
    let r = &c.lists[0].rows[0];
    (r.text.full(), r.level)
}

#[test]
fn projects_headline_and_groups_are_the_bars_board_count() {
    let of = |board| {
        projects(&crate::projects::Projects {
            cards: vec![Default::default(); 2],
            board,
            ..Default::default()
        })
    };
    let parts = |c: &Card| -> Vec<(String, String)> {
        c.parts
            .iter()
            .take_while(|p| p.label != "In flight")
            .map(|p| (p.label.full().into(), p.value.full().into()))
            .collect()
    };
    let own = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter().map(|(l, n)| ((*l).into(), (*n).into())).collect()
    };
    let c = of(Some(board_of(3, 1)));
    assert_eq!((c.big.full(), c.unit.as_str()), ("15", "not started"));
    assert_eq!(c.level, Level::Ok);
    assert_eq!(
        parts(&c),
        own(&[
            ("Next", "3"),
            ("Planned", "5"),
            ("Scheduled", "2"),
            ("On you", "4"),
            ("Stuck", "1"),
            ("Lab projects", "2"),
        ])
    );
    // Stuck shows only when there are any, as on the chip.
    assert!(parts(&of(Some(board_of(3, 0))))
        .iter()
        .all(|(l, _)| l != "Stuck"));
    // Groups dispatch could not sort: the total still shows, at warn, and no group reads 0.
    let mut unsorted = board_of(3, 0);
    unsorted.sorted = None;
    unsorted.why = Some("dispatch's record is 2h old".into());
    let c = of(Some(unsorted));
    assert_eq!((c.big.full(), c.level), ("14", Level::Warn));
    assert_eq!(parts(&c), own(&[("Lab projects", "2")]));
    assert_eq!(why(&c), ("dispatch's record is 2h old", Level::Warn));
    // A board not read is unknown, never 0.
    let c = of(None);
    assert_eq!((c.big.full(), c.level), ("?", Level::Warn));
    assert_eq!(why(&c), ("board not read", Level::Warn));
}

#[test]
fn projects_list_who_has_work_in_flight_and_count_nobody_waiting_or_hot() {
    let p = |name: &str, waiting: usize, hot: usize, running: usize| crate::projects::Card {
        project: name.into(),
        waiting,
        hot,
        running: vec![Default::default(); running],
        ..Default::default()
    };
    let ps = crate::projects::Projects {
        cards: vec![
            p("quiet", 0, 0, 0),
            p("hot", 0, 4, 0),
            p("binks", 2, 1, 0),
            p("busy", 0, 0, 3),
        ],
        board: Some(board_of(3, 0)),
        ..Default::default()
    };
    let c = projects(&ps);
    // Waiting is Needs you's and Hot is the tab's: no pill, level or bar here says either.
    assert!(c
        .parts
        .iter()
        .all(|p| p.label != "Waiting" && p.label != "Hot"));
    assert_eq!((c.level, c.bar.is_empty()), (Level::Ok, true));
    let rows: Vec<_> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.sub.full()))
        .collect();
    // In flight is the one definition the phone and the Projects tab share; the sub says what
    // ran, so a project that only waits reads "none running", never a blank.
    assert_eq!(rows, [("busy", "3 running"), ("binks", "none running")]);
    assert_eq!(
        c.lists[0].rows[0].link.as_ref().unwrap().href(),
        "#projects/busy"
    );
    assert_eq!(projects(&Default::default()).level, Level::Nodata);
    // No day-log record with points is no Growing part, never a 0.
    assert!(c.parts.iter().all(|p| p.label != "Growing"));
    let grew = |net: i64| crate::projects::Card {
        board_7d: Some(crate::board_flow::BoardFlow {
            net,
            ..Default::default()
        }),
        ..Default::default()
    };
    let read = projects(&crate::projects::Projects {
        cards: vec![grew(120), grew(-5), grew(0), grew(7)],
        ..Default::default()
    });
    let growing = read.parts.iter().find(|p| p.label == "Growing").unwrap();
    assert_eq!((growing.value.full(), growing.level), ("2", Level::Warn));
    // Nothing grew: the part reads 0 and is green (`Card::drawn` then leaves it out).
    let calm = projects(&crate::projects::Projects {
        cards: vec![grew(-5), grew(0)],
        ..Default::default()
    });
    let growing = calm.parts.iter().find(|p| p.label == "Growing").unwrap();
    assert_eq!((growing.value.full(), growing.level), ("0", Level::Ok));
    // A read that failed is said, and a green card never hides it.
    let c = projects(&crate::projects::Projects {
        errors: vec![crate::display::Shown::note("notes projects: exit 1")],
        ..ps
    });
    assert_eq!(
        (c.level, c.error.as_ref().map(Shown::full)),
        (Level::Warn, Some("notes projects: exit 1"))
    );
}
