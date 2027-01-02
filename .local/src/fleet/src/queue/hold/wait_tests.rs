//! What a hold reads: a desk start, a night set, a review, a row and a task body.

use super::tests::{done, item, pr_glue, script, world};
use super::*;
use fleet_base::test_util::{write, Scratch};

#[test]
fn task_body_cuts_the_comment_block_and_nothing_else() {
    let c = "2026-12-10T17:40:00Z human: keep the old flag";
    let a = "2026-12-10T18:00:00Z item:x-p1: done";
    assert_eq!(task_body("fix it"), "fix it");
    assert_eq!(
        task_body(&format!("fix it\n\n## Comments\n{c}\n{a}")),
        "fix it"
    );
    assert_eq!(
        task_body(&format!("fix it\n## Comments\n{c}\n\n")),
        "fix it"
    );
    // A heading with no comment line under it, or a line that is no comment, is task text.
    let plain = "fix it\n## Comments\nnone yet";
    assert_eq!(task_body(plain), plain);
    assert_eq!(task_body("fix it\n## Comments\n"), "fix it\n## Comments\n");
    let spaced = "fix it\n## Comments\n2026-12-10T17:40:00Z the human: hi";
    assert_eq!(task_body(spaced), spaced);
    // Only the last block counts: an earlier one is task text.
    let two = format!("a\n## Comments\n{c}\nb\n## Comments\n{a}");
    assert_eq!(task_body(&two), format!("a\n## Comments\n{c}\nb"));
    assert_eq!(task_body(&format!("## Comments\n{c}")), "");
}

#[test]
fn a_desk_start_holds_its_resource_for_its_minutes_alone() {
    let s = Scratch::new("hold-desk-start");
    let w = world(&s);
    let starting = |mins: i64, res: &str| {
        let at = clock::utc_z(clock::now() - mins * 60);
        item(
            &w,
            "running",
            "d",
            &format!("desk_start: desk\nstarted: {at}\n"),
        );
        Eval::new(&w).desk_starting(res)
    };
    assert_eq!(starting(5, "desk"), "d");
    assert_eq!(starting(11, "desk"), "", "past desk_start_min");
    assert_eq!(starting(5, "gpu"), "", "another resource");
}

#[test]
fn a_nightly_that_cannot_be_read_holds_like_one_still_to_run() {
    let s = Scratch::new("hold-nightly");
    let mut w = world(&s);
    let mut pending = |body: &str| {
        w.schedules = script(&s.0.join("bin/schedules"), body);
        Eval::new(&w).nightly_pending("o/r", "2026-12-08T12:00", "")
    };
    assert_eq!(pending("exit 0"), "");
    assert_eq!(pending("exit 1"), "schedules state unreadable");
    assert_eq!(pending("echo night; exit 1"), "night");
}

#[test]
fn a_review_ends_an_after_only_when_its_pr_closed_unmerged() {
    let s = Scratch::new("hold-dead-review");
    let mut w = world(&s);
    w.glue = pr_glue(&s);
    for (slug, pr) in [("closed", 2), ("merged", 3), ("open", 1)] {
        write(
            &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
            &format!("slug: {slug}\nstatus: ok\ntags: validate\nreview_pr: o/r#{pr}\nfinished: 2026-12-01T00:00:00Z\n---\n"),
        );
    }
    done(&w, "plain", "ok");
    let dead = |after: &str| {
        let f = item(&w, "queued", "x", after);
        Eval::new(&w).dead_review(Path::new(&f))
    };
    assert_eq!(dead(""), None);
    assert_eq!(dead("after: plain merged open\n"), None);
    assert_eq!(
        dead("after: plain closed\n"),
        Some(("closed".to_string(), "o/r#2".to_string()))
    );
}

#[test]
fn an_afters_own_close_or_a_slug_no_row_has_asks_the_board_nothing() {
    let _no_program_runs = fleet_base::test_util::calls::Script::new();
    let s = Scratch::new("hold-after-no-row");
    let w = world(&s);
    done(&w, "ar-9", "failed");
    let mut e = Eval::new(&w);
    assert_eq!(e.after_status("ar-9"), "failed");
    assert_eq!(e.after_status("never"), "");
}
