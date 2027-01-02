//! A fact checked both ways: the public head and its private PR each need the other, so the head lands first once the
//! private PR can land. The sandbox repos and the forge script are flow.rs's.

use super::*;

/// The head names c and private PR #8 adds row c, with a `both` file on public main: each needs the other. The private
/// PR's head, which carries the private queue doc workflow.
fn both_ways(f: &Fx) -> String {
    f.private_pr(8);
    f.head_has("both", "");
    g(&f.public, &["push", "-q", "origin", "HEAD:main"]);
    g(&f.public, &["fetch", "-q", "origin"]);
    f.head_has("code.ids", "a\nb\nc\n");
    f.private_main("a\nb\n");
    g(&f.private, &["checkout", "-qb", "row-c"]);
    put(&format!("{}/rows", f.private), "a\nb\nc\n");
    put(
        &format!("{}/.forgejo/workflows/queue-doc.yml", f.private),
        "name: queue doc\n\non:\n  pull_request:\n",
    );
    g(&f.private, &["add", "-A"]);
    g(&f.private, &["commit", "-qm", "row c"]);
    g(
        &f.private,
        &["push", "-q", "origin", "HEAD:refs/pull/8/head"],
    );
    let head = g(&f.private, &["rev-parse", "HEAD"]);
    g(&f.private, &["checkout", "-q", "main"]);
    head
}

#[test]
fn a_fact_checked_both_ways_lands_the_head_first_with_a_line_naming_the_private_pr_to_land_next() {
    let mut f = Fx::new("ov-both");
    let head = both_ways(&f);
    let s = script();
    // Its queue doc check reads public main, which lacks the head, so it is red until the head lands: not the PR's own.
    let checks = statuses(&[
        ("queue doc / queue doc (pull_request)", "FAILURE"),
        ("tests / uncovered (pull_request)", "SUCCESS"),
    ]);
    s.ok("pr-head-checks", &checks);
    private_ready(&s);
    let said = f.passed();
    assert!(said.contains("each need the other"), "{said}");
    assert!(
        said.contains(
            "land it next (agent-land 8 --repo kblack0610/.dotfiles-private --item hc-x)"
        ),
        "{said}"
    );
    // ar-12342: both asked about the private PR at its own head, the protected files against private main.
    let them = "--pr 8 --repo kblack0610/.dotfiles-private --fj forge.example/kblack0610/.dotfiles-private --pr-ref kblack0610/.dotfiles-private#8";
    let asked = format!("protected-gate {them} --base main --remote overlay --item hc-x");
    assert_eq!(s.count(&asked), 1, "{:?}", s.log());
    assert_eq!(
        s.count(&format!("pr-head-checks {them} -- {head}")),
        1,
        "{:?}",
        s.log()
    );
}

#[test]
fn a_fact_checked_both_ways_whose_private_pr_waits_on_the_humans_yes_to_a_protected_file_is_refused_naming_the_ask(
) {
    // ar-12342: public #7484 merged on this pass while dotfiles-private#801 waited on the human's yes to factory.json.
    let mut f = Fx::new("ov-both-protected");
    both_ways(&f);
    let s = script();
    s.ok(
        "pr-head-checks",
        &statuses(&[("tests / uncovered (pull_request)", "SUCCESS")]),
    );
    s.on(
        "protected-gate",
        3,
        "#8 changes .config/agentctl/factory/factory.json, which only the human may approve: ask Ab12Cd is waiting on them. Nothing merged; re-run once they answer\n",
        "",
    );
    let why = f.refused();
    assert!(
        why.contains("#42 and kblack0610/.dotfiles-private#8 each need the other"),
        "{why}"
    );
    assert!(why.contains("ask Ab12Cd is waiting on them"), "{why}");
    assert_eq!(s.count("pr-head-checks"), 1);
    assert!(f.clones_gone());
}

/// ar-12944: private 869 was asked about its protected file 50 minutes after its check went red. A red private PR is
/// refused on its checks, and its protected files are never read, so no ask is posted for it.
#[test]
fn a_fact_checked_both_ways_whose_private_pr_has_a_red_check_of_its_own_is_refused_naming_it_and_asks_nothing(
) {
    let mut f = Fx::new("ov-both-red");
    both_ways(&f);
    let s = script();
    s.ok("protected-gate", "protected: no protected file changed\n");
    let red = statuses(&[
        ("queue doc / queue doc (pull_request)", "FAILURE"),
        ("tests / uncovered (pull_request)", "FAILURE"),
    ]);
    s.ok("pr-head-checks", &red);
    let why = f.refused();
    assert!(
        why.contains("it cannot now: its checks are red: tests / uncovered (pull_request);"),
        "{why}"
    );
    assert!(!why.contains("queue doc / queue doc"), "{why}");
    assert_eq!(s.count("protected-gate"), 0, "{:?}", s.log());
}

#[test]
fn a_fact_checked_both_ways_whose_private_pr_is_behind_private_main_is_refused_before_its_checks_are_read(
) {
    // ar-13057: public #7589 landed on dotfiles-private#877's checks from a head seven hours behind private main.
    let mut f = Fx::new("ov-both-behind");
    both_ways(&f);
    f.private_main_has("other", "x\n");
    let s = script();
    private_ready(&s);
    let why = f.refused();
    assert!(why.contains("it cannot now: its head "), "{why}");
    assert!(why.contains("does not hold private main"), "{why}");
    assert_eq!(s.count("pr-head-checks"), 0, "{:?}", s.log());
    assert_eq!(s.count("protected-gate"), 0, "{:?}", s.log());
}
