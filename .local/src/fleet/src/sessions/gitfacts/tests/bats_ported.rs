//! The fleet_sessions_prs.bats cases that drove pr_of_head and sync_facts, each test named as its
//! bats case was (ar-11844).

use super::*;

/// Was fleet_sessions_prs.bats "pr_of_head: the PR holding HEAD wins, then the branch's or
/// upstream's; no PRs or no match is nothing (ar-2304)", its ar-1582 rows.
#[test]
fn pr_of_head_the_pr_holding_head_wins_then_the_branchs_or_upstreams_no_prs_or_no_match_is_nothing()
{
    let s = stack("gf-of-up", |sh, _| {
        format!(
            "agent-69\t9\tMERGED\tPASS\t9999\t-\nfeat/y\t3\tOPEN\tPASS\t{top}\t-\nmain\t2\tOPEN\tPASS\t{top}\t-\n",
            top = sh[1]
        )
    });
    let p = pass(&s);
    let head = &s.shas[0];
    let n = |branch: &str, up: &str| {
        pr_of_head(&p, &s.dir, branch, head, up, "").map(|r| field(&r, 1).to_string())
    };
    // An open PR of the upstream whose head holds HEAD outranks a newer finished one of the slot
    // name (ar-1582).
    assert_eq!(n("agent-69", "feat/y").as_deref(), Some("3"));
    // Negative control: an upstream that is the default branch names no PR, so the slot name's
    // own is it.
    assert_eq!(n("agent-69", "main").as_deref(), Some("9"));
    // With no open one holding HEAD, the newest of the names is still it.
    let key = runs::prs_key(&s.dir, &s.cache).unwrap();
    // A head no object has, in full: a short one like 3333 is read as an object prefix and, when a
    // test commit's sha starts with it, names that commit (a flake, PR run 52625406108).
    std::fs::write(
        &key,
        "agent-69\t9\tMERGED\tPASS\t9999\t-\nfeat/y\t3\tOPEN\tPASS\t3333333333333333333333333333333333333333\t-\n",
    )
    .unwrap();
    assert_eq!(n("agent-69", "feat/y").as_deref(), Some("9"));
    // A detached HEAD (no branch name) matches no row, and an empty store names nothing.
    assert_eq!(n("", ""), None);
    std::fs::write(&key, "").unwrap();
    assert_eq!(n("agent-69", "feat/y"), None);
}

/// Was fleet_sessions_prs.bats "end to end: the same conflict at a new head is the same fact;
/// conflicting again after a resolve is new": the fork is the conflict fact's base.
#[test]
fn the_same_conflict_at_a_new_head_is_the_same_fact_conflicting_again_after_a_resolve_is_new() {
    let (_s, dir) = repo("gf-sync-fork");
    let on_main = |body: &str| {
        git(&dir, &["checkout", "-q", "main"]);
        std::fs::write(Path::new(&dir).join("a"), body).unwrap();
        git(&dir, &["commit", "-qam", body]);
        git(&dir, &["checkout", "-q", "topic"]);
    };
    git(&dir, &["checkout", "-qb", "topic"]);
    std::fs::write(Path::new(&dir).join("a"), "mine").unwrap();
    git(&dir, &["commit", "-qam", "mine"]);
    on_main("theirs");
    let first = sync_facts(&dir, "main", "HEAD");
    let fork = first.rsplit(' ').next().unwrap().to_string();
    assert!(first.starts_with("1 yes "), "{first}");
    // A push that does not take main in, and main moving on again: still the same fork.
    commit(&dir, "b");
    on_main("theirs again");
    assert_eq!(sync_facts(&dir, "main", "HEAD"), format!("2 yes {fork}"));
    // The session resolves it (merges main in), is clean, then main conflicts with it again.
    git(
        &dir,
        &["merge", "-q", "-X", "ours", "main", "-m", "merge main"],
    );
    assert_eq!(sync_facts(&dir, "main", "HEAD"), "0 no -");
    on_main("theirs a third time");
    let again = sync_facts(&dir, "main", "HEAD");
    assert!(again.starts_with("1 yes "), "{again}");
    assert!(
        !again.ends_with(&fork),
        "a new conflict has a new fork: {again}"
    );
}
