//! The desk turn's tests (hold.rs desk_wait): one waiter per release on a desk, by class, and none on a
//! pause (ar-11679). Its own file, as hold.rs sits at the 1500-line cap.

use super::tests::{item, script, world};
use super::*;
use crate::test_util::Scratch;

#[test]
fn the_desk_reads_presence_for_an_auth_waiter_and_the_classes_for_two_classes_alone() {
    let s = Scratch::new("hold-desk-lazy");
    let mut w = world(&s);
    let log = s.0.join("probes");
    w.presence = script(
        &s.0.join("bin/presence2"),
        &format!("echo presence >> {}; echo here", log.display()),
    );
    w.hold_bin = script(
        &s.0.join("bin/agent-hold2"),
        &format!(
            "case $1 in check) exit 0;; desks) echo desk;; classes) echo classes >> {}; printf 'other\\t5\\tx\\nauth\\t1\\ty\\n';; esac",
            log.display()
        ),
    );
    let probes = || fs::read_to_string(&log).unwrap_or_default();
    item(&w, "queued", "a", "tags: hold:desk\n");
    let b = item(&w, "queued", "b", "tags: hold:desk\n");
    let mut e = Eval::new(&w);
    assert_eq!(
        e.hold("", "hold:desk", &b, "", false).why,
        "hold:desk (behind a, other)"
    );
    assert_eq!(
        probes(),
        "",
        "one class and no auth waiter: neither is read"
    );
    let u = item(&w, "queued", "u", "tags: hold:desk desk:auth\n");
    let mut e = Eval::new(&w);
    assert_eq!(
        e.hold("", "hold:desk", &b, "", false).why,
        "hold:desk (behind u, auth)"
    );
    assert_eq!(e.hold("", "hold:desk desk:auth", &u, "", false).why, "");
    assert_eq!(probes(), "presence\nclasses\n", "each once an evaluation");
}

#[test]
fn a_held_resource_holds_unless_it_grants_the_items_names_and_the_desk_goes_by_class() {
    let s = Scratch::new("hold-desk");
    let mut w = world(&s);
    w.hold_bin = script(
        &s.0.join("bin/agent-hold2"),
        r#"case $1 in
  check) for a; do [ "$a" = ar-9 ] && exit 0; done; [ "$2" = busy ] && { echo "held: busy by s1: why"; exit 1; }; exit 0;;
  grants) echo ar-9;;
  desks) echo desk;;
  classes) printf 'other\t5\tthe default\nauth\t1\ta 2FA code\n';;
esac"#,
    );
    let granted = item(&w, "queued", "g", "row: ar:ar-9\n");
    let held = item(&w, "queued", "h", "");
    let mut e = Eval::new(&w);
    // The granted item's row, read and ungated: its gates are not under test.
    e.taken = Some(Box::new(gate::Taken::with_rows(
        &w,
        &[("ar-9", Some(&[]))],
        &[],
    )));
    assert_eq!(
        e.hold("", "hold:busy", &held, "", false).why,
        "hold:busy (by s1: why)"
    );
    assert_eq!(e.hold("", "hold:busy", &granted, "", false).why, "");
    // A free resource goes to the best class first: auth before other.
    let other = item(&w, "queued", "o", "tags: hold:desk\n");
    let auth = item(&w, "queued", "u", "tags: hold:desk desk:auth\n");
    let mut e = Eval::new(&w);
    assert_eq!(e.hold("", "hold:desk desk:auth", &auth, "", false).why, "");
    assert_eq!(
        e.hold("", "hold:desk", &other, "", false).why,
        "hold:desk (behind u, auth)"
    );
}

#[test]
fn a_free_resource_no_claim_ever_took_is_no_desk_so_its_waiters_all_start() {
    // ar-11679: 38 items requeued behind the dispatch pause waited one desk turn each after its release.
    let s = Scratch::new("hold-no-desk");
    let mut w = world(&s);
    w.hold_bin = script(
        &s.0.join("bin/agent-hold2"),
        "case $1 in check) exit 0;; desks) echo mac-desktop;; esac",
    );
    item(&w, "queued", "a", "tags: hold:dispatch\n");
    let b = item(&w, "queued", "b", "tags: hold:dispatch\n");
    item(&w, "queued", "c", "tags: hold:mac-desktop\n");
    let d = item(&w, "queued", "d", "tags: hold:mac-desktop\n");
    let mut e = Eval::new(&w);
    assert_eq!(e.hold("", "hold:dispatch", &b, "", false).why, "");
    // Control: a claimed resource still goes to one waiter per release.
    assert_eq!(
        e.hold("", "hold:mac-desktop", &d, "", false).why,
        "hold:mac-desktop (behind c, other)"
    );
    // A desks list that cannot be read keeps the turn.
    w.hold_bin = script(
        &s.0.join("bin/agent-hold3"),
        "case $1 in check) exit 0;; desks) exit 2;; esac",
    );
    assert_eq!(
        Eval::new(&w).hold("", "hold:dispatch", &b, "", false).why,
        "hold:dispatch (behind a, other)"
    );
}
