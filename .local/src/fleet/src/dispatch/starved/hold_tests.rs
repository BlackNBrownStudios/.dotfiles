//! What a hold, load, a full fleet, a twin or a failed record does to the probe's verdict.

use super::tests::{facts, item, none, run, NOW};
use super::*;
use fleet_base::test_util::{write, Scratch};

const OLD: i64 = NOW - 7200;
const STOPPED: &str =
    "Dispatch stopped 2h05m: no account has room. Clears when an account is back under its pace.";

/// The item with one more field, `"from":"shepherd"`.
fn with(item: &str, field: &str) -> String {
    format!("{},{field}}}", item.strip_suffix('}').unwrap())
}

// 2026-11-10: the human's four urgent items sat 4h, 2h of it under a hold that read as "nothing is starved" (ar-1432).
#[test]
fn only_the_humans_urgent_item_trips_through_a_hold_or_load() {
    let agents = with(&item("agents", "urgent", OLD), r#""from":"shepherd""#);
    let fresh = item("fresh", "urgent", NOW - 300);
    let (waits, mine) = (
        format!("{agents}\n{fresh}"),
        format!("{agents}\n{fresh}\n{}", item("mine", "urgent", OLD)),
    );
    let mut f = facts(&none, &none);
    f.started = None;
    f.dispatch_held = true;
    f.gate = "held (agent-hold dispatch) by binks: load 72.9".into();
    f.queue = waits.clone();
    assert_eq!(run(&f).0, 0, "an agent's urgent and a fresh one wait on it");
    f.queue = mine.clone();
    let (rc, out, _) = run(&f);
    assert_eq!(rc, 1);
    assert!(
        out.starts_with("dispatch is held (agent-hold dispatch) by binks: load 72.9; the human's urgent items wait on it")
            && out.contains("  mine (urgent from the human"),
        "{out}"
    );
    assert!(!out.contains("agents") && !out.contains("fresh"), "{out}");
    f.dispatch_held = false;
    f.gate = "load 30.00 on 24 cores".into();
    f.queue = waits;
    let (rc, out, _) = run(&f);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with("held by load (load 30.00 on 24 cores), so nothing is starved"),
        "{out}"
    );
    f.queue = mine;
    let (rc, out, _) = run(&f);
    assert_eq!(rc, 1);
    assert!(
        out.starts_with("held by load (load 30.00 on 24 cores), and the human's urgent items wait on it:\n  mine (urgent from the human"),
        "{out}"
    );
}

// 2026-11-10: a run start of another item cleared four urgent items 2h behind a full account.
#[test]
fn an_urgent_item_trips_though_a_pass_started_another_one() {
    let mut f = facts(&none, &none);
    f.queue = format!(
        "{}\n{}",
        item("moving", "high", OLD),
        item("stuck", "urgent", OLD)
    );
    let (rc, out, _) = run(&f);
    assert_eq!(rc, 1);
    assert!(out.contains("  stuck (urgent, queued q-stuck)"), "{out}");
    // NEGATIVE CONTROL: an urgent item queued inside the window
    f.queue = item("stuck", "urgent", NOW - 300);
    assert_eq!(run(&f).0, 0);
}

#[test]
fn a_full_fleet_holds_no_red_and_hides_no_standing_hold() {
    let mut f = facts(&none, &none);
    f.started = None;
    f.live_counts = r#"{"dispatch":3,"stalled":0}"#.into();
    f.free = Some(0);
    let high = item("stuck", "high", OLD);
    f.queue = format!(
        "{high}\n{}",
        with(&item("hot", "high", OLD), r#""tags":"red cause:ab""#)
    );
    let (rc, out, _) = run(&f);
    assert_eq!(rc, 1);
    assert!(out.contains("  hot (high, red, queued q-hot)"), "{out}");
    f.queue = high;
    assert_eq!(run(&f).0, 0);
    f.stopped = STOPPED.into();
    let (rc, out, marks) = run(&f);
    assert_eq!((rc, marks), (1, vec!["hold".to_string()]));
    assert!(
        out.contains(STOPPED) && !out.contains("stuck (high"),
        "{out}"
    );
}

// 2026-11-06: with every account full and another source open, each pass the load gate held too read "held by load",
// and queue-starved cleared five times under one hold.
#[test]
fn a_standing_hold_trips_over_a_run_start_and_load_hides_it_only_while_an_account_has_room() {
    let q = Scratch::new("starved-stopped");
    let mut f = facts(&none, &none);
    f.stopped = STOPPED.into();
    f.gate = "fleet-assess says HOLD".into();
    f.room = 1;
    let (rc, out, _) = starved_run(&f, &q.0, None);
    assert_eq!(rc, 1);
    assert!(
        out.starts_with(&format!(
            "reason: dispatch stopped over 30 min\n{STOPPED}\n"
        )),
        "{out}"
    );
    f.room = 0;
    let (rc, out, _) = starved_run(&f, &q.0, None);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "held by load (fleet-assess says HOLD), so nothing is starved"
        )
    );
}

// validate-ar-8107-225b6ad6 sat in two queued files for 4h on 2026-12-08, and starved read the queue as moving.
#[test]
fn a_twin_trips_a_moving_queue_and_a_held_one_and_its_line_is_the_last() {
    let q = Scratch::new("starved-twin");
    let (a, b) = (q.0.join("queued/1-twin.md"), q.0.join("running/2-twin.md"));
    write(&a, "slug: twin\n");
    write(&b, "slug: twin\n");
    let mut f = facts(&none, &none);
    for held in [false, true] {
        f.dispatch_held = held;
        let (rc, out, marks) = starved_run(&f, &q.0, None);
        assert_eq!((rc, marks), (1, Some(vec!["twin".to_string()])));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0],
            "reason: a queue item in two active files, which no pass can start"
        );
        // triage files under the last line, and a held probe's own "nothing is starved" is gone
        assert!(
            lines.len() == 2 && lines[1].starts_with("twin is one item in 2 active files: "),
            "{out}"
        );
    }
    // NEGATIVE CONTROL: one copy gone
    std::fs::remove_file(&b).unwrap();
    assert_eq!(starved_run(&f, &q.0, None).0, 0);
}

// A record write that failed every pass left stuck_rows with nothing to read, so starved went quiet (ar-9357).
#[test]
fn a_record_that_fails_to_write_trips_under_a_hold_too() {
    let q = Scratch::new("starved-rowstate");
    let mut f = facts(&none, &none);
    f.dispatch_held = true;
    let fail = |n: i64| format!(r#"{{"since":{NOW},"n":{n},"why":"disk full"}}"#);
    let (rc, out, _) = starved_run(&f, &q.0, Some(&fail(3)));
    assert_eq!(rc, 1);
    assert!(
        out.contains("failed to write on 3 passes in a row") && !out.contains("nothing is starved"),
        "{out}"
    );
    // the last line, which triage files under, carries no count
    assert!(
        out.lines().last().unwrap().starts_with(
            "the pass row-state record fails to write on every pass, so starved cannot name"
        ),
        "{out}"
    );
    // NEGATIVE CONTROL: one failed pass; the next may write
    assert_eq!(starved_run(&f, &q.0, Some(&fail(1))).0, 0);
}

#[test]
fn a_held_fill_trips_over_a_run_start_and_an_item_over_the_limit_outranks_its_failed_walk() {
    let q = Scratch::new("starved-fill");
    let one = || Ok(vec!["row".to_string()]);
    let streak = format!("5 {} {NOW}", NOW - 31 * 60);
    let mut f = facts(&one, &none);
    f.fill_rec = streak.clone();
    let (rc, out, marks) = starved_run(&f, &q.0, None);
    assert_eq!((rc, marks), (1, Some(vec!["fill".to_string()])));
    assert!(out.starts_with("reason: the fill held on every pass over 30 min on a board behind origin, with rows to pick\n"), "{out}");
    // NEGATIVE CONTROL: a streak whose last pass is over the limit old
    f.fill_rec = format!("9 {} {}", NOW - 3 * 1800, NOW - 31 * 60);
    assert_eq!(starved_run(&f, &q.0, None).0, 0);
    // rows that do not read are `unreadable:` alone, which Sentinel reads first, so never beside a real trip (ar-10975)
    let bad = || Err(());
    let mut g = facts(&bad, &none);
    g.fill_rec = streak;
    assert_eq!(run(&g).0, 2);
    g.queue = item("stuck", "urgent", OLD);
    let (rc, out, _) = run(&g);
    assert_eq!(rc, 1);
    assert!(
        out.contains("stuck (urgent") && !out.contains("unreadable:"),
        "{out}"
    );
}
