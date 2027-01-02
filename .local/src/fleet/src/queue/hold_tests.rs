//! Hold words and releases hold.rs's own tests do not pin; a sibling, as hold.rs is at its size.

use super::hold::tests::{item, world};
use super::hold::{rbw_pending, Eval, Hold, World};
use fleet_base::test_util::{write, Scratch};
use std::fs;

#[test]
fn a_live_slug_holds_its_after_past_an_old_done_record_and_a_failed_close_is_dead() {
    let s = Scratch::new("hold-tests-after");
    let w = world(&s);
    let done = |status: &str| {
        write(
            &w.dir.join("done/2026-12-01/1-1-first.md"),
            &format!("slug: first\nstatus: {status}\nfinished: 2026-12-01T00:00:00Z\n---\n"),
        );
    };
    let x = item(&w, "queued", "x", "from: shepherd\n");
    let hold = || Eval::new(&w).hold("first", "", &x, "", false);
    // The old done record alone releases; the same slug active again holds in every state.
    done("ok");
    assert_eq!(hold(), Hold::default());
    for state in ["queued", "running", "review"] {
        let f = item(&w, state, "first", "");
        assert_eq!(hold().why, "after first", "{state}");
        fs::remove_file(f).unwrap();
    }
    done("failed");
    let h = hold();
    assert!(h.dead);
    assert_eq!(h.why, "after first closed failed, dead: it never releases (queue first again, or set after= without it); who closed it and why: agent-queue show first");
    item(&w, "queued", "first", "");
    assert_eq!(
        hold().why,
        "after first",
        "queued again over a failed close"
    );
}

#[test]
fn an_at_tag_holds_to_its_moment_and_any_other_tag_is_a_label() {
    let s = Scratch::new("hold-tests-at");
    let mut w = world(&s);
    for now in ["02:00", "03:59", "12:00"] {
        w.now = Some(now.into());
        let h = Eval::new(&w).hold("", "ui night", "", "", false);
        assert_eq!(h, Hold::default(), "{now}");
    }
    let why = |w: &World, tags: &str| Eval::new(w).hold("", tags, "", "", false).why;
    w.now = Some("2026-12-08T12:00".into());
    assert_eq!(why(&w, "at/1800 ui"), "at/1800");
    // The retired colon spelling holds as dead, never passes (ar-12177).
    assert!(why(&w, "at:18:00 ui").starts_with("at:18:00 is the retired colon spelling"));
    // A dated tag holds across days, past the hour of the day before.
    assert_eq!(why(&w, "at/2026-12-09/0900"), "at/2026-12-09/0900");
    assert_eq!(why(&w, "at/0900"), "");
    w.now = Some("2026-12-09T08:59".into());
    assert_eq!(why(&w, "at/2026-12-09/0900"), "at/2026-12-09/0900");
    w.now = Some("2026-12-09T09:00".into());
    assert_eq!(why(&w, "at/2026-12-09/0900"), "");
}

// ar-2474
#[test]
fn a_folderless_rbw_entry_is_not_released_by_a_foldered_twin() {
    let s = Scratch::new("hold-tests-rbw");
    let w = world(&s);
    // The world's listing holds f/k alone.
    assert_eq!(
        Eval::new(&w).hold("", "rbw//k", "", "", false).why,
        "rbw//k (not in rbw yet)"
    );
    assert_eq!(rbw_pending("/k", "listed\nf\tk\n\tk"), "");
}

#[test]
fn a_pr_closed_unmerged_says_it_never_releases() {
    let s = Scratch::new("hold-tests-pr");
    let w = world(&s);
    write(&w.pr_cache.join("o_r_8"), "CLOSED\n");
    let h = Eval::new(&w).hold("", "pr/o/r/8", "", "", false);
    assert!(h.dead);
    assert_eq!(
        h.why,
        "pr/o/r/8 closed unmerged, never releases: drop the item or set its tags without it"
    );
}
