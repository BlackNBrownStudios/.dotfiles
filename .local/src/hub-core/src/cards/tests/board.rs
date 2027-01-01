use super::*;

#[test]
fn board_counts_open_rows_and_puts_late_then_requested_then_up_next_first() {
    use crate::tasks::{Feed, Row};
    let r = |id: &str, section: &str, rank: u64| Row {
        wire: board_feed::Row {
            profile: "personal".into(),
            project: Some("db".into()),
            owner: Some("agent".into()),
            state: "open".into(),
            id: Some(id.into()),
            section: Some(section.into()),
            rank,
            ..Default::default()
        },
        title: crate::display::Shown::name(&format!("row {id}")),
        ..Default::default()
    };
    // The big number and doing are the feed's `totals` (notes' one count), never a recount
    // of the rows the card ranks.
    let mut f = Feed {
        day: "2026-11-18".into(),
        totals: Some(crate::tasks::Totals {
            open: 5,
            doing: 1,
            agent: 5,
            ..Default::default()
        }),
        rows: vec![
            r("db-1", "now", 1),
            r("db-2", "next", 2),
            r("db-3", "backlog", 3),
            r("db-4", "backlog", 4),
            r("db-5", "next", 5),
        ],
        done: vec![{
            let mut r = r("db-9", "done", 9);
            r.wire.state = "done".into();
            r.wire.closed = Some("2026-11-18".into());
            r
        }],
        ..Default::default()
    };
    f.rows[0].wire.state = "doing".into();
    f.rows[2].wire.requested = true;
    f.rows[3].wire.due = Some("2026-11-17".into());
    let c = board(&f);
    assert_eq!((c.big.full(), c.unit.as_str()), ("5", "open"));
    // Negative control: a feed with no totals (an older notes) is a failed card, never a 0.
    let none = board(&Feed {
        totals: None,
        ..f.clone()
    });
    assert_eq!(none.big, NO_DATA.to_uppercase());
    assert!(none
        .error
        .as_ref()
        .is_some_and(|e| e.full().contains("no totals")));
    assert_eq!(c.level, Level::Red);
    let parts = c.counts();
    assert_eq!(parts, [("Doing", "1"), ("Requested", "1"), ("Late", "1")]);
    // A recorded release window adds the tiers line's Sprint after the other parts, 0 open
    // included; none recorded (above, and committed 0 with rows open) adds no part.
    let with_sprint = |open, committed| {
        let mut w = f.clone();
        w.totals.as_mut().unwrap().sprint = crate::tasks::Sprint { open, committed };
        board(&w)
    };
    let and = |s: &'static str| {
        let mut v = parts.clone();
        v.push(("Sprint", s));
        v
    };
    assert_eq!(with_sprint(3, 4).counts(), and("3/4"));
    assert_eq!(with_sprint(0, 4).counts(), and("0/4"));
    assert_eq!(with_sprint(2, 0).counts(), parts);
    // The windows by project ride in the card's (i), one line each, none with none recorded.
    let counted = &c.counted;
    assert!(!counted.full().contains("Sprint by project"), "{counted}");
    let mut w = f.clone();
    w.sprints = vec![crate::tasks::SprintLine {
        line: "db v0.3.0 1/2 cut Thu 14:00 build held".into(),
        ..Default::default()
    }];
    let (counted, want) = (board(&w).counted, "db v0.3.0 1/2 cut Thu 14:00 build held");
    assert!(
        counted
            .full()
            .ends_with(&format!("Sprint by project:\n{want}")),
        "{counted}"
    );
    // Late, then requested; Up next rows wait until neither is left, and doing is never listed.
    let first: Vec<_> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.level))
        .collect();
    assert_eq!(first, [("row db-4", Level::Red), ("row db-3", Level::Warn)]);
    assert_eq!(c.lists[0].head, "Where to look first");
    // A late row already started is still late.
    f.rows[3].wire.state = "doing".into();
    assert_eq!(board(&f).lists[0].rows[0].text, "row db-4");
    f.rows[3].wire.state = "open".into();
    assert_eq!(c.lists[0].rows[0].sub, "db - backlog, due 11-17");
    assert_eq!(
        c.lists[0].rows[0].link.as_ref().unwrap().href(),
        "#projects/rows/db-4"
    );
    // Nothing late or asked for: the card says what is up next.
    f.rows[2].wire.requested = false;
    f.rows[3].wire.due = None;
    let c = board(&f);
    assert_eq!((c.lists[0].head.full(), c.level), ("Up next", Level::Ok));
    assert_eq!(c.lists[0].rows[0].text, "row db-2");
}

// A row held to a future `#at/` date is no place to look: it stays off the Tasks card's late and
// requested counts and its lists until its date, when the feed stops carrying `held_until`.
#[test]
fn board_leaves_a_held_row_out_of_the_places_to_look() {
    use crate::tasks::{Feed, Row};
    let r = |id: &str| Row {
        wire: board_feed::Row {
            profile: "bnb".into(),
            project: Some("db".into()),
            owner: Some("agent".into()),
            state: "open".into(),
            id: Some(id.into()),
            section: Some("next".into()),
            requested: true,
            due: Some("2026-11-17".into()),
            ..Default::default()
        },
        title: crate::display::Shown::name(&format!("row {id}")),
        ..Default::default()
    };
    let mut f = Feed {
        day: "2026-11-18".into(),
        totals: Some(crate::tasks::Totals {
            open: 1,
            ..Default::default()
        }),
        rows: vec![r("db-1"), r("db-2")],
        ..Default::default()
    };
    f.rows[1].wire.due = None;
    f.rows[1].wire.held_until = Some("2026-12-08T12:15".into());
    let c = board(&f);
    let texts: Vec<_> = c.lists[0].rows.iter().map(|x| x.text.full()).collect();
    assert_eq!(texts, ["row db-1"], "the held row is not listed");
    assert_eq!(
        (c.value("Late"), c.value("Requested")),
        (Some("1"), Some("0"))
    );
    // Negative control: once its date has passed the feed drops `held_until`, and the row is back.
    f.rows[1].wire.held_until = None;
    let c = board(&f);
    assert_eq!(
        (c.value("Late"), c.value("Requested")),
        (Some("1"), Some("1"))
    );
    assert_eq!(c.lists[0].rows.len(), 2);
}
