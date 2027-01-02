use super::tests::{commit, git, pass, repo, rows, stack, Stack};
use super::*;
use fleet_base::test_util::Scratch;

/// ar-8333: a closed PR whose head holds HEAD holds nothing, and HEAD is read from the clone.
#[test]
fn pr_holding_head_skips_a_closed_holder_and_reads_head_from_the_clone() {
    let s = stack("gf-hold-closed", |shas, _| {
        format!(
            "feat-top\t3\tOPEN\t-\t{}\t-\nshut\t1\tCLOSED\t-\t{}\t-\n",
            shas[2], shas[1]
        )
    });
    let p = pass(&s);
    let n = |h: &str| pr_holding_head(&p, &s.dir, h).map(|r| field(&r, 1).to_string());
    assert_eq!(n(&s.shas[0]).as_deref(), Some("3"));
    assert_eq!(n("HEAD").as_deref(), Some("3"));
}

/// The stack's rows with the slot branch agent-69's merged #9 on the head `slot` picks and
/// the open #3 on d, which holds HEAD (b).
fn slot_rows(slot: fn(&[String; 3], &str) -> String) -> impl Fn(&[String; 3], &str) -> String {
    move |shas: &[String; 3], other: &str| {
        format!(
            "agent-69\t9\tMERGED\t-\t{}\t-\nfeat-y\t3\tOPEN\t-\t{}\t-\n",
            slot(shas, other),
            shas[2]
        )
    }
}

/// ar-1582: slot branch agent-69 read the bare name's old merged #2125, not the open PR its
/// work went out in. With files ahead, a finished PR of the slot's name that does not hold
/// HEAD yields to the open PR that does. It stays when it holds HEAD, when its head is not in
/// this clone, with nothing ahead, and for a worker's HEAD this clone lacks.
#[test]
fn pr_for_head_keeps_a_finished_pr_by_name_unless_it_misses_head() {
    let n = |s: &Stack, ahead: &str, head: &str| {
        pr_for_head(&pass(s), &s.dir, "agent-69", ahead, head, "", "")
            .map(|r| field(&r, 1).to_string())
    };
    let side = stack("gf-slot-side", slot_rows(|_, other| other.to_string()));
    assert_eq!(n(&side, "1", "").as_deref(), Some("3"));
    let b = side.shas[0].clone();
    assert_eq!(n(&side, "1", &b).as_deref(), Some("3"), "a worker's head");
    assert_eq!(n(&side, "0", "").as_deref(), Some("9"), "nothing ahead");
    let gone = "0".repeat(40);
    assert_eq!(
        n(&side, "1", &gone).as_deref(),
        Some("9"),
        "a head not here"
    );
    let holds = stack("gf-slot-holds", slot_rows(|shas, _| shas[2].clone()));
    assert_eq!(n(&holds, "1", "").as_deref(), Some("9"));
    let unknown = stack("gf-slot-unk", slot_rows(|_, _| "0".repeat(40)));
    assert_eq!(n(&unknown, "1", "").as_deref(), Some("9"));
}

/// ar-10315: two sessions on one HEAD under stacked PRs. An owned PR that holds HEAD wins; one
/// that does not, or none, falls back to the oldest open holder.
#[test]
fn pr_for_head_falls_back_to_the_oldest_holder_when_the_owned_pr_misses_head() {
    let s = stack("gf-own-miss", rows);
    let p = pass(&s);
    let n = |head: &str, own: &str| {
        pr_for_head(&p, &s.dir, "slot", "1", head, "", own).map(|r| field(&r, 1).to_string())
    };
    assert_eq!(n("", "3").as_deref(), Some("3"));
    assert_eq!(n(&s.shas[0], "3").as_deref(), Some("3"), "a worker's head");
    assert_eq!(
        n("", "1").as_deref(),
        Some("2"),
        "owned, closed, not holding"
    );
    assert_eq!(n("", "12").as_deref(), Some("2"), "owned, not in the store");
    assert_eq!(n("", "").as_deref(), Some("2"));
}

/// ar-8487: on razer-laptop the tick's `cat-file -e` lazy-fetched a 56802-object pack from a
/// blob:none clone and fleet-state.service timed out. A commit such a clone lacks reads
/// absent to each probe pr_for_head makes: has_commit, the cat-file batch and merge-base.
#[test]
fn a_commit_a_blob_none_clone_lacks_reads_absent_not_lazy_fetched() {
    let (_src_s, src) = repo("gf-lazy-src");
    git(&src, &["config", "uploadpack.allowFilter", "true"]);
    git(&src, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let s = Scratch::new("gf-lazy");
    let dir = s.0.join("c").to_string_lossy().into_owned();
    let url = format!("file://{src}");
    git(&src, &["clone", "-q", "--filter=blob:none", &url, &dir]);
    commit(&src, "late");
    let late = remote::git(&src, &["rev-parse", "HEAD"]).unwrap();
    let head = remote::git(&dir, &["rev-parse", "HEAD"]).unwrap();
    assert!(!has_commit(&dir, &late));
    assert!(commits_among(&dir, &[&late]).is_empty());
    assert!(!is_ancestor(&dir, &head, &late));
    // NEGATIVE CONTROL: the clone is partial, so a probe without the env fetches the commit.
    assert!(git_ok(
        &dir,
        &["cat-file", "-e", &format!("{late}^{{commit}}")]
    ));
    assert!(has_commit(&dir, &late));
}

/// The bucket of a finished session (quiet an hour, its item parked in review with PR #8158) on
/// `dir`'s git_facts, and its conflicts cell.
fn finished_bucket(p: &Pass, dir: &str) -> (String, String) {
    let facts = git_facts(
        p,
        &Checkout {
            dir,
            edited: "",
            foreign: "",
            own: "",
            tops: "",
        },
    );
    // git dirty ahead pr state ci in_pr branch behind conflicts ...
    let g: Vec<&str> = facts.split(' ').collect();
    let mut args = vec!["idle", "0", "0", "0", "60"];
    args.extend(&g[..7]);
    args.extend([
        "-",
        "1/1",
        "-",
        g[9],
        "-",
        "-",
        "-",
        "review:ar-13211 pr 8158",
    ]);
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    let rule = super::super::bucket::Rule {
        idle_min: 10,
        stale_min: 120,
        hung: "HUNG".into(),
        ended: "ENDED".into(),
    };
    let b = super::super::bucket::session_bucket(&super::super::bucket::Facts::new(&args), &rule);
    (b, g[9].to_string())
}

/// ar-13408: #8158, stacked on #8058's branch, read STALLED on the conflict #8058 had with main
/// though its session was finished. An open PR is measured against its own base.
#[test]
fn a_stacked_pr_conflicts_only_with_its_own_base() {
    let (_r, dir) = repo("gf-stacked-r");
    git(
        &dir,
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    );
    let put = |file: &str, body: &str| {
        std::fs::write(Path::new(&dir).join(file), body).unwrap();
        git(&dir, &["add", file]);
        git(&dir, &["commit", "-qm", body]);
    };
    let remote_ref = |name: &str, at: &str| {
        git(
            &dir,
            &["update-ref", &format!("refs/remotes/origin/{name}"), at],
        );
    };
    // feat/base (the other PR's branch) and main change `a` differently; feat/top is stacked on
    // feat/base, whose later commit `moved` changes the file feat/top adds.
    git(&dir, &["checkout", "-qb", "moved"]);
    put("a", "base");
    remote_ref("feat/base", "HEAD");
    git(&dir, &["checkout", "-qb", "feat/top"]);
    put("top", "top");
    git(&dir, &["checkout", "-q", "moved"]);
    put("top", "moved");
    git(&dir, &["checkout", "-q", "main"]);
    put("a", "main");
    remote_ref("main", "HEAD");
    git(&dir, &["remote", "set-head", "origin", "main"]);
    git(&dir, &["checkout", "-q", "feat/top"]);
    let head = remote::git(&dir, &["rev-parse", "HEAD"]).unwrap();
    let c = Scratch::new("gf-stacked-c");
    let cache = c.0.to_string_lossy().into_owned();
    let key = runs::prs_key(&dir, &cache).unwrap();
    let on = |base: &str| {
        let row = format!("feat/top\t8158\tOPEN\tPASS\t{head}\t-\tfalse\t{base}\n");
        std::fs::write(&key, row).unwrap();
        finished_bucket(&super::super::fills::tests::pass(&cache, ""), &dir)
    };
    let done = "DONE PR #8158 parked for review, its item ar-13211 owns it";
    let stalled = "STALLED PR #8158 conflicts with its base branch";
    assert_eq!(on("feat/base"), (done.into(), "no".into()));
    // A base this clone has not fetched is unknown, never main's answer.
    assert_eq!(on("feat/unfetched"), (done.into(), "-".into()));
    // NEGATIVE CONTROLS: the same head conflicts with main as its base, with no base in the store
    // (the default branch), and with its own base once that moved on.
    assert_eq!(on("main"), (stalled.into(), "yes".into()));
    assert_eq!(on(""), (stalled.into(), "yes".into()));
    remote_ref("feat/base", "moved");
    assert_eq!(on("feat/base"), (stalled.into(), "yes".into()));
}

/// The lease holder's clone has only a Forgejo remote; a row's origin is the GitHub mirror.
#[test]
fn worker_clone_matches_a_forgejo_clone_to_its_mirror_in_any_case() {
    let (_s, dir) = repo("gf-clone-fj");
    git(
        &dir,
        &["remote", "add", "forgejo", "https://fj.example/o/r.git"],
    );
    assert_eq!(
        worker_clone(&dir, "git@github.com:O/r.git"),
        Some(dir.clone())
    );
}

/// A commit made after the PR's head went out is work the PR lacks.
#[test]
fn a_head_past_its_pr_is_not_in_it_and_one_at_behind_or_in_the_base_is() {
    let (_s, dir) = repo("gf-head-in-pr");
    let first = git(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["checkout", "-qb", "topic"]);
    commit(&dir, "b");
    let sent = git(&dir, &["rev-parse", "HEAD"]);
    let held = |oid: &str, base: &str| {
        let pr = Pr {
            oid: oid.into(),
            ..Pr::of(None)
        };
        head_in_pr(&dir, &pr, base)
    };
    assert!(held(&sent, "main"), "at the PR's head");
    commit(&dir, "c");
    assert!(!held(&sent, "main"), "a commit past it");
    assert!(held(&sent, "topic"), "in the base");
    assert!(held("", "main"), "no head known");
    assert!(held(&"0".repeat(40), "main"), "a head this clone lacks");
    git(&dir, &["checkout", "-q", &first]);
    assert!(held(&sent, "main"), "behind it");
}

#[test]
fn a_branchs_upstream_is_named_less_its_remote_and_one_with_none_is_empty() {
    let (_s, dir) = repo("gf-upstream");
    let head = git(&dir, &["rev-parse", "HEAD"]);
    assert_eq!(upstream(&dir), "");
    git(&dir, &["remote", "add", "origin", &dir]);
    git(&dir, &["update-ref", "refs/remotes/origin/feat/x", &head]);
    git(&dir, &["branch", "-q", "-u", "origin/feat/x"]);
    assert_eq!(upstream(&dir), "feat/x");
}
