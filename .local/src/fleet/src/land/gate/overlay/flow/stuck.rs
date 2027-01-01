//! ar-12969: a private PR the suites read as green at the base whose own checks are red cannot land first, so the head
//! lands first only on the human's yes, asked through the pair gate.

use super::*;

/// ar-12969: the private PR #7 the suites read as green at the base, whose own checks build against public main and are
/// red, as dotfiles-private#828's were until public #7570 landed.
/// PROTECTED is the protected-file op's answer on it, `(exit, line)`.
fn private_stuck((rc, protected): (i32, &str)) -> (Fx, Script) {
    let f = Fx::new("ov-stuck");
    f.private_pr(7);
    let s = script();
    s.ok(
        "pr-head-checks",
        &statuses(&[
            ("notes-cli / notes-cli (pull_request)", "FAILURE"),
            ("tests / uncovered (pull_request)", "SUCCESS"),
        ]),
    );
    s.on("protected-gate", rc, protected, "");
    (f, s)
}

const CLEAR: (i32, &str) = (0, "protected: no protected file changed\n");

#[test]
fn a_private_pr_whose_own_checks_are_red_cannot_land_first_so_the_human_is_asked_whether_the_head_lands_first(
) {
    let (mut f, s) = private_stuck(CLEAR);
    s.on(
        "pair-gate",
        3,
        "#42 lands before kblack0610/.dotfiles-private#7, whose own checks are red, which only the human may approve: posted ask Pq34Rs. Nothing merged; re-run once they answer\n",
        "",
    );
    let why = f.refused();
    assert!(!why.contains("--partial"), "{why}");
    assert!(
        why.contains("(notes-cli / notes-cli (pull_request))"),
        "{why}"
    );
    assert!(why.contains("lands first only on the human's yes"), "{why}");
    assert!(why.contains("posted ask Pq34Rs"), "{why}");
    assert_eq!(s.count("pair-gate --pr 42 "), 1, "{:?}", s.log());
    assert!(f.clones_gone());
}

#[test]
fn on_the_humans_yes_the_head_lands_first_naming_the_private_pr_to_land_next() {
    let (mut f, s) = private_stuck(CLEAR);
    s.ok(
        "pair-gate",
        "#42 lands before kblack0610/.dotfiles-private#7, whose own checks are red, and the human approved it (ask Pq34Rs)\n",
    );
    let said = f.passed();
    assert!(
        said.contains("the human approved it (ask Pq34Rs)"),
        "{said}"
    );
    assert!(
        said.contains(
            "land it next (agent-land 7 --repo kblack0610/.dotfiles-private --item hc-x)"
        ),
        "{said}"
    );
    assert!(f.clones_gone());
}

#[test]
fn a_stuck_private_pr_that_waits_on_a_protected_file_asks_nothing() {
    let (mut f, s) = private_stuck((
        3,
        "#7 changes .config/agentctl/factory/factory.json, which only the human may approve: ask Ab12Cd is waiting on them. Nothing merged; re-run once they answer\n",
    ));
    let why = f.refused();
    assert!(
        why.contains("only when kblack0610/.dotfiles-private#7 can land right after it"),
        "{why}"
    );
    assert!(why.contains("ask Ab12Cd is waiting on them"), "{why}");
    assert_eq!(s.count("pair-gate"), 0, "{:?}", s.log());
}

#[test]
fn a_stuck_private_pr_behind_private_main_asks_nothing_since_the_merge_up_would_void_the_yes() {
    let (mut f, s) = private_stuck(CLEAR);
    f.private_main_has("other", "x\n");
    let why = f.refused();
    assert!(
        why.contains("only when kblack0610/.dotfiles-private#7 can land right after it"),
        "{why}"
    );
    assert!(why.contains("does not hold private main"), "{why}");
    assert_eq!(s.count("pair-gate"), 0, "{:?}", s.log());
}
