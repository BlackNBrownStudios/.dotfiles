//! The rail's inbox and backlog nodes read the board feed ([`Board`]), never fleet-bench's
//! snapshot of it nor the list counts handed in (ar-8423). The bar said 96 waiting for ten
//! minutes while the inbox page said 84 (2026-12-19): the snapshot is a copy up to 10 minutes old.
use super::*;

/// The feed says 84 waiting and 156 on Board; the fixture snapshot's steps still say 4 and 312.
fn live() -> Board {
    Board {
        inbox: Some(84),
        agents: Some(agents(156)),
    }
}

#[test]
fn the_inbox_and_backlog_read_the_feed_never_the_snapshot() {
    use crate::tasks;
    let today = "2026-12-07";
    let (rows, items) = listed_tasks(today);
    let counts = tasks::stage_counts(&rows, today);
    for k in SOURCED {
        assert!(!counts.contains_key(k), "{k} has no list count: {counts:?}");
    }
    // A list count handed in must not win either.
    let mut handed = counts;
    handed.extend([("inbox", 99), ("backlog", 99)].map(|(k, n)| (k.to_string(), n)));
    let q = Queue {
        items,
        ..Queue::default()
    };
    let read = Ok(Some(pipe(1.0)));
    let rail = Rail::build_counted(Some(&q), Some(&read), live(), &stages(), 0, Some(&handed));
    assert_eq!(node_at(&rail, "inbox").count.as_deref(), Some("84"));
    assert_eq!(node_at(&rail, "backlog").count.as_deref(), Some("156"));
    let bare = Rail::build(Some(&q), Some(&read), live(), &stages(), 0);
    for k in ["inbox", "backlog"] {
        assert_eq!(node_at(&rail, k).count, node_at(&bare, k).count, "{k}");
    }
    // NEGATIVE CONTROL: with no feed they say `-`, never the snapshot's 4 and 312 nor the list's 99.
    let none = Rail::build_counted(
        Some(&q),
        Some(&read),
        Board::default(),
        &stages(),
        0,
        Some(&handed),
    );
    assert_eq!(node_at(&none, "inbox").count, None);
    assert_eq!(node_at(&none, "backlog").count, None);
}

#[test]
fn the_feed_counts_hold_with_no_snapshot_read() {
    // fleet-bench's snapshot unread or absent leaves the feed's two counts standing.
    for read in [
        None,
        Some(Ok(None)),
        Some(Err("pipeline: broken".to_string())),
    ] {
        let rail = Rail::build(Some(&queue()), read.as_ref(), live(), &stages(), 0);
        assert_eq!(
            node_at(&rail, "inbox").count.as_deref(),
            Some("84"),
            "{read:?}"
        );
        assert_eq!(
            node_at(&rail, "backlog").count.as_deref(),
            Some("156"),
            "{read:?}"
        );
    }
}

#[test]
fn board_of_reads_the_feeds_inbox_total_and_backlog() {
    let feed: crate::tasks::Feed = serde_json::from_value(serde_json::json!({
        "day": "2026-12-19", "rows": [], "done": [],
        "totals": {"board": agents(156), "agent": 156},
        "inbox": {"total": 84, "outbox": 0, "sheets": 84}
    }))
    .unwrap();
    assert_eq!(Board::of(Some(&feed)), live());
    assert_eq!(Board::of(None), Board::default());
    // A feed with no `inbox` or `totals` object counts nothing, never 0.
    let old: crate::tasks::Feed =
        serde_json::from_value(serde_json::json!({"day": "2026-12-19", "rows": [], "done": []}))
            .unwrap();
    assert_eq!(Board::of(Some(&old)), Board::default());
}

#[test]
fn a_failed_board_feed_leaves_the_queue_counted_and_the_feed_states_unknown() {
    use crate::tasks;
    let today = "2026-12-07";
    // The board feed failed: only the queue's own rows are listed, and no feed counts.
    let (mut rows, items) = listed_tasks(today);
    rows.retain(|r| r.queue_item.is_some());
    let counts = tasks::stage_counts(&rows, today);
    let q = Queue {
        items,
        ..Queue::default()
    };
    let read = Ok(Some(pipe(1.0)));
    let rail = Rail::build_counted(
        Some(&q),
        Some(&read),
        Board::default(),
        &stages(),
        0,
        Some(&counts),
    );
    for k in ["queued", "running", "review"] {
        assert_eq!(node_at(&rail, k).count.as_deref(), Some("1"), "{k}");
    }
    assert_eq!(node_at(&rail, "backlog").count, None);
    assert_eq!(node_at(&rail, "inbox").count, None);
}

#[test]
fn the_backlog_says_its_groups_and_why_its_rows_wait() {
    let of = |board: Board| {
        let rail = Rail::build(Some(&queue()), None, board, &stages(), 0);
        let n = node_at(&rail, "backlog");
        let facts: Vec<String> = n.facts.iter().map(ToString::to_string).collect();
        let subs: Vec<_> = n
            .subs
            .iter()
            .map(|s| (s.text.full().to_string(), s.hot))
            .collect();
        (n.count.clone(), subs, facts.join("; "))
    };
    let (count, subs, facts) = of(live());
    assert_eq!(count.as_deref(), Some("156"));
    assert_eq!(subs, [("5 next".to_string(), false)]);
    assert!(
        facts.contains("70 working, 5 next, 0 on you, 81 on other work, 0 on a date, 0 stuck"),
        "{facts}"
    );
    assert!(facts.contains("81 under a hold"), "{facts}");
    // NEGATIVE CONTROL: rows with no groups still count, and their groups read `?`, never 0.
    let (count, subs, facts) = of(Board {
        agents: Some(BoardCount {
            open: 156,
            why: Some("dispatch's row record is 2h old".into()),
            ..BoardCount::default()
        }),
        ..live()
    });
    assert_eq!(count.as_deref(), Some("156"));
    assert_eq!(subs, [("? next".to_string(), true)]);
    assert!(facts.contains("dispatch's row record is 2h old"), "{facts}");
}
