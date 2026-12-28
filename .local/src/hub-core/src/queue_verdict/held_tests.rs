//! The held and checkout trips' lines (ar-10197, ar-11157), kept beside queue_verdict.rs so that file stays under its size cap.

use super::tests::judge;
use super::UP_NEXT;
use crate::bar::Ready;
use crate::home::Level;

#[test]
fn a_held_trip_is_its_own_red_dispatch_line() {
    // ar-10197: a held queue item is named on its own line, never as "unnamed".
    let l = judge(&[
        "watch_queue_starved.tripped=1",
        "summary_dispatch.starve_held=1",
    ])
    .lines(Ready::default);
    let t = l
        .iter()
        .find(|l| l.text.full().contains("board row could carry"))
        .unwrap_or_else(|| panic!("{l:?}"));
    assert_eq!(
        (t.level, t.act.full(), t.node, t.to.as_str()),
        (
            Level::Red,
            "Run fleet-dispatch starved",
            "dispatch",
            UP_NEXT
        )
    );
    assert!(
        !l.iter()
            .any(|l| l.text.full().contains("does not say on what")),
        "{l:?}"
    );
}

#[test]
fn a_checkout_trip_is_its_own_red_dispatch_line() {
    // ar-11157: an item held on a missing checkout is named on its own line, never as "unnamed".
    let l = judge(&[
        "watch_queue_starved.tripped=1",
        "summary_dispatch.starve_checkout=1",
    ])
    .lines(Ready::default);
    let t = l
        .iter()
        .find(|l| l.text.full().contains("has cloned"))
        .unwrap_or_else(|| panic!("{l:?}"));
    assert_eq!(
        (t.level, t.act.full(), t.to.as_str()),
        (Level::Red, "Run fleet-dispatch starved", UP_NEXT)
    );
    assert!(
        !l.iter()
            .any(|l| l.text.full().contains("does not say on what")),
        "{l:?}"
    );
}
