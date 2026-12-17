//! The rail's inbox and backlog nodes read the snapshot, whatever list counts are handed in (ar-8423).
use super::*;

#[test]
fn the_inbox_and_backlog_read_the_snapshot_whatever_counts_the_lists_hand() {
    use crate::tasks;
    let today = "2026-12-07";
    let (rows, items) = listed_tasks(today);
    let counts = tasks::stage_counts(&rows, today);
    for k in SNAPSHOT_COUNTED {
        assert!(!counts.contains_key(k), "{k} has no list count: {counts:?}");
    }
    // The lists move after the snapshot (ar-8423): the board holds 2 agent rows, the snapshot
    // says 312, the bar's figure; a stale 99 handed in must not win.
    let mut handed = counts;
    handed.extend([("inbox", 99), ("backlog", 99)].map(|(k, n)| (k.to_string(), n)));
    let q = Queue {
        items,
        ..Queue::default()
    };
    let read = Ok(Some(pipe(1.0)));
    let rail = Rail::build_counted(Some(&q), Some(&read), &stages(), 0, Some(&handed));
    assert_eq!(node_at(&rail, "backlog").count.as_deref(), Some("312"));
    assert_eq!(node_at(&rail, "inbox").count.as_deref(), Some("4"));
    let bare = Rail::build(Some(&q), Some(&read), &stages(), 0);
    for k in SNAPSHOT_COUNTED {
        assert_eq!(node_at(&rail, k).count, node_at(&bare, k).count, "{k}");
    }
    // With no snapshot they say `-`, never the list's 99.
    let none = Rail::build_counted(Some(&q), None, &stages(), 0, Some(&handed));
    assert_eq!(node_at(&none, "inbox").count, None);
    assert_eq!(node_at(&none, "backlog").count, None);
}

#[test]
fn a_failed_board_feed_leaves_the_queue_counted_and_the_snapshot_states_on_it() {
    use crate::tasks;
    let today = "2026-12-07";
    // The board feed failed: only the queue's own rows are listed.
    let (mut rows, items) = listed_tasks(today);
    rows.retain(|r| r.queue_item.is_some());
    let counts = tasks::stage_counts(&rows, today);
    let q = Queue {
        items,
        ..Queue::default()
    };
    let read = Ok(Some(pipe(1.0)));
    let rail = Rail::build_counted(Some(&q), Some(&read), &stages(), 0, Some(&counts));
    for k in ["queued", "running", "review"] {
        assert_eq!(node_at(&rail, k).count.as_deref(), Some("1"), "{k}");
    }
    assert_eq!(node_at(&rail, "backlog").count.as_deref(), Some("312"));
    assert_eq!(node_at(&rail, "inbox").count.as_deref(), Some("4"));
}
