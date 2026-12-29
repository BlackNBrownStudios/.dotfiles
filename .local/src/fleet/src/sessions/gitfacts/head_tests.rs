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
