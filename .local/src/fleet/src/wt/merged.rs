//! Whether a tree's work has landed: on the trunk, on its upstream, on a remote branch of a repo
//! fetched with --prune this run, or in the head of a MERGED PR the PR store holds. A scan over many
//! trees reads the store once ([`Scan::read`]) and carries it in its [`Run`].

use super::run::Run;
use super::{git_fed, git_ok};
use agent_core::forge::remote::{self, git, Hosts};
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// One scan's read of the store: every MERGED PR head, and per repo walked, the commits those heads
/// hold that no remote ref does. Why once: the store is 11 MB of JSON on a worker, and the slot scan
/// read it once per held tree, 13.6s of a 28s `wt new` on hp-victus, which under load ran past
/// fleet-dispatch's 90s ssh deadline (ar-9172).
#[derive(Clone, Default)]
pub struct Scan {
    /// The store was read for this scan; false means each tree reads it for itself.
    pub read: bool,
    pub heads: Vec<String>,
    mains: HashSet<String>,
    only: HashSet<(String, String)>,
}

impl Scan {
    /// Read the store once for a scan over many trees, and for each of `mains` walk those heads once
    /// past its remote refs (the commits [`head_pass_fails`] reads). A read that failed with no rows is
    /// no scan, so each tree then reads for itself and a store busy for a moment pins no merged tree for
    /// the whole scan; a partial read (a stale repo, exit 1 with rows) is kept, since every later read
    /// would answer the same. A main whose walk fails is left out, and its trees walk for themselves.
    pub fn read(mains: &[String]) -> Scan {
        let (heads, ok) = store_heads_all();
        if !ok && heads.is_empty() {
            return Scan::default();
        }
        let mut scan = Scan {
            read: true,
            heads,
            ..Scan::default()
        };
        if scan.heads.is_empty() {
            return scan;
        }
        for main in mains.iter().filter(|m| !m.is_empty()) {
            let Some(only) = walk_heads(main, &scan.heads, &["--not", "--remotes"]) else {
                continue;
            };
            let only = only.lines().filter(|l| !l.is_empty());
            scan.only
                .extend(only.map(|oid| (main.clone(), oid.to_string())));
            scan.mains.insert(main.clone());
        }
        scan
    }

    /// The scan a line each, for `agent-core wt scan-warm`: `H<TAB><head>`, `M<TAB><main>` for a repo
    /// walked, `O<TAB><main><TAB><oid>` for a commit only those heads hold.
    pub fn lines(&self) -> Vec<String> {
        let heads = self.heads.iter().map(|h| format!("H\t{h}"));
        let mains = self.mains.iter().map(|m| format!("M\t{m}"));
        let only = self.only.iter().map(|(m, oid)| format!("O\t{m}\t{oid}"));
        let mut out: Vec<String> = heads.chain(mains).chain(only).collect();
        out.sort();
        out
    }
}

/// An oid as the store writes one: 40 to 64 lowercase hex digits.
fn is_oid(s: &str) -> bool {
    (40..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The head oid of each MERGED PR in the store's answer to `prs <args>`, kept when `keep` takes its
/// row; and whether the store answered in full (exit 0). Rows count only from a full answer, or with
/// `partial` from a stale one too (exit 1 with rows, as `pr_store --partial` reads it: a merge the
/// store holds stays true). A store that does not start, or one that is behind (exit 3), answers nothing.
fn store_heads(
    args: &[&str],
    partial: bool,
    keep: impl Fn(&fleet_base::json::Value) -> bool,
) -> (Vec<String>, bool) {
    let mut c = Command::new(crate::schedules::program());
    c.arg("prs")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let Ok(out) = fleet_base::output(&mut c) else {
        return (Vec::new(), false);
    };
    let ok = out.status.success();
    if !ok && !(partial && out.status.code() == Some(1)) {
        return (Vec::new(), false);
    }
    let heads = fleet_base::json::parse(&String::from_utf8_lossy(&out.stdout))
        .map(|v| {
            v.items()
                .iter()
                .filter(|r| r.get("state").and_then(|s| s.as_str()) == Some("MERGED") && keep(r))
                .filter_map(|r| r.get("head_sha").and_then(|s| s.as_str()))
                .filter(|h| is_oid(h))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (heads, ok)
}

/// Every MERGED PR head in every repo's store rows, a stale repo's too; whether the store answered
/// in full.
fn store_heads_all() -> (Vec<String>, bool) {
    store_heads(&["all", "--state", "merged"], true, |_| true)
}

/// The head oid of each MERGED PR from `branch`, read under the store key of the forge `dir` lands on
/// (checkout_store_key: Forgejo for home-config, whose origin is the GitHub mirror with no PRs,
/// 2026-11-18), or, when that finds none, every MERGED PR head the store holds, any repo's, sorted and
/// unique: the caller walks HEAD against them, so a tree whose HEAD is in a merged PR's history reads
/// landed. That answers for a PR whose branch the store lacks (a Forgejo PR first read after the merge
/// deleted it), a detached tree, whose PR may be another repo's (2026-12-08), and a validate tree cut
/// from a PR head that took more commits before the merge (ar-9558). Fails closed: a store that cannot
/// answer or an oid that is not hex gives nothing, which keeps a tree.
pub fn merged_pr_heads(dir: &str, branch: &str, scan: &Scan) -> Vec<String> {
    if !branch.is_empty() {
        let key = remote::checkout_store_key(
            dir,
            &Hosts::from_env(),
            &remote::state_dir(),
            &fleet_store::map_path(),
        );
        if let Some(key) = key {
            let (heads, _) = store_heads(
                &[&key, "--state", "merged", "--branch", branch],
                false,
                |r| r.get("branch").and_then(|b| b.as_str()) == Some(branch),
            );
            if !heads.is_empty() {
                return heads;
            }
        }
    }
    let mut heads = if scan.read {
        scan.heads.clone()
    } else {
        store_heads_all().0
    };
    heads.sort();
    heads.dedup();
    heads
}

/// `git rev-list --ignore-missing --stdin <args>` in `dir` with `revs` on stdin (an oid or `^<oid>` a
/// line), never fetching one `dir` lacks; None when the walk or the listing fails. Every walk over the
/// store's merged heads goes through here. Why: in a partial clone git fetched each missing head from the
/// promisor, one at a time; a gc ran past its 3600s step on 16783 heads (ar-9783), and a slot scan's
/// walk held a dispatch kick for 4h (ar-9889). Only the revs `dir` holds reach rev-list, by its one
/// object listing: for each one a repo lacks git rescans its pack dir, and the playground clone has
/// 2137 packs, so one walk of 16,937 heads took 380s; the listing names every object without reading
/// one, 1.6s, the walk 0.4s (ar-9905).
fn walk_heads(dir: &str, revs: &[String], args: &[&str]) -> Option<String> {
    let lazy = crate::ancestry::NO_LAZY_FETCH;
    let mut held = String::new();
    if !revs.is_empty() {
        let want: HashSet<&str> = revs
            .iter()
            .map(|r| r.strip_prefix('^').unwrap_or(r))
            .filter(|k| !k.is_empty())
            .collect();
        let mut c = remote::git_cmd(
            dir,
            &[
                "cat-file",
                "--batch-all-objects",
                "--unordered",
                "--batch-check=%(objectname)",
            ],
        );
        c.envs(lazy.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = fleet_base::spawn(&mut c).ok()?;
        let mut found = HashSet::new();
        for line in BufReader::new(child.stdout.take()?).lines() {
            let line = line.ok()?;
            if want.contains(line.as_str()) {
                found.insert(line);
            }
        }
        if !child.wait().ok()?.success() {
            return None;
        }
        for r in revs {
            if found.contains(r.strip_prefix('^').unwrap_or(r)) {
                held.push_str(r);
                held.push('\n');
            }
        }
    }
    let mut full = vec!["rev-list", "--ignore-missing", "--stdin"];
    full.extend_from_slice(args);
    git_fed(dir, &full, &held, lazy)
}

/// Each commit of a `rev-list --parents` listing is a merge whose combined diff is empty. A clean merge
/// adds nothing; a conflict resolution or an edit made in the merge does, and `--cc` shows it. A failed
/// diff-tree prints nothing too, so its status is read apart from its output.
fn all_clean_merges<'a>(dir: &str, walk: impl Iterator<Item = &'a str>) -> bool {
    walk.filter(|l| !l.trim().is_empty()).all(|l| {
        l.split_whitespace().count() > 2
            && git(
                dir,
                &[
                    "diff-tree",
                    "--no-commit-id",
                    "--cc",
                    l.split_whitespace().next().unwrap_or_default(),
                ],
            )
            .is_some_and(|d| d.is_empty())
    })
}

fn not_lines(heads: &[String]) -> Vec<String> {
    heads.iter().map(|h| format!("^{h}")).collect()
}

/// Every commit HEAD reaches past the remote refs and `heads` is a clean merge. A head this repo lacks
/// is ignored, which only keeps the tree. With HEAD in a head the walk is empty: landed.
fn nothing_only_here(dir: &str, heads: &[String]) -> bool {
    // --ignore-missing would drop an unborn HEAD too, and an empty walk reads as landed.
    if !git_ok(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
        return false;
    }
    walk_heads(
        dir,
        &not_lines(heads),
        &["--parents", "HEAD", "--not", "--remotes"],
    )
    .is_some_and(|out| all_clean_merges(dir, out.lines()))
}

/// The scan's walk already shows that [`landed`]'s head pass fails for `dir`: HEAD reaches, past the
/// remote refs, a commit no MERGED PR head holds that is not a clean merge. The branch read only
/// narrows the heads to a subset, so a tree that fails against every head fails against its branch's
/// too. False when the scan walked nothing for `dir`'s repo or HEAD does not resolve: the caller then
/// judges the tree the exact way. Why: on hp-victus each held tree that reached the head pass cost a
/// branch read and a walk against all 16,796 merged heads (about 0.65s), 13s of a 24s slot scan
/// (2026-12-15, ar-9795). This walk is 10ms a tree.
fn head_pass_fails(dir: &str, main: Option<&str>, scan: &Scan) -> bool {
    let Some(main) = main.map(str::to_string) else {
        return false;
    };
    if !scan.mains.contains(&main) {
        return false;
    }
    let Some(out) = git(
        dir,
        &["rev-list", "--parents", "HEAD", "--not", "--remotes"],
    ) else {
        return false;
    };
    let unheld = out.lines().filter(|l| {
        let c = l.split_whitespace().next().unwrap_or_default();
        !c.is_empty() && !scan.only.contains(&(main.clone(), c.to_string()))
    });
    !all_clean_merges(dir, unheld)
}

/// The tree at `path` holds no work `base` (the trunk ref) lacks. Any of four is enough. HEAD is an
/// ancestor of `base` (merged). Every commit is on its upstream (pushed, PR open): waiting for the merge
/// to land locally kept trees for days after they were done. HEAD is on any remote branch, in a repo
/// fetched with --prune this run ([`Run::pruned`], so a branch deleted on the server is never
/// taken for pushed work): a tree cut with `worktree add -b <b> origin/main` tracks origin/main, and a
/// plain push never moves that, so 86 of 132 held trees read "unpushed" (2026-11-18). Or a MERGED PR
/// holds HEAD, or HEAD moved on from it by clean merges only ([`merged_pr_heads`], [`nothing_only_here`]):
/// a squash merge leaves HEAD no ancestor of the trunk and the forge deletes the branch, so every
/// squash-merged tree was held forever (2026-10-23, 15-20 GB each in unity-core-playground).
pub fn landed(run: &Run, path: &str, base: &str) -> bool {
    if git_ok(path, &["merge-base", "--is-ancestor", "HEAD", base]) {
        return true;
    }
    if git_ok(path, &["rev-parse", "--verify", "--quiet", "@{upstream}"])
        && git(path, &["rev-list", "@{upstream}..HEAD"]).is_some_and(|o| o.is_empty())
    {
        return true;
    }
    let main = remote::main_checkout(path).map(|m| m.display().to_string());
    if main.as_deref().is_some_and(|m| run.pruned(m)) && super::repo::submodule_pushed(path, "HEAD")
    {
        return true;
    }
    if head_pass_fails(path, main.as_deref(), &run.scan) {
        return false;
    }
    let branch = git(path, &["symbolic-ref", "--short", "-q", "HEAD"]).unwrap_or_default();
    let heads = merged_pr_heads(path, &branch, &run.scan);
    !heads.is_empty() && nothing_only_here(path, &heads)
}

/// Every commit `rev` reaches past the remote refs is in the head of a MERGED PR on `branch`, or of
/// any MERGED PR ([`merged_pr_heads`]). bundle-state's question, asked of a rev that is not `dir`'s HEAD.
pub fn in_merged_pr(dir: &str, branch: &str, rev: &str, scan: &Scan) -> bool {
    // --ignore-missing would drop a rev this repo lacks too, and an empty walk reads as landed.
    if !git_ok(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ],
    ) {
        return false;
    }
    let heads = merged_pr_heads(dir, branch, scan);
    !heads.is_empty()
        && walk_heads(
            dir,
            &not_lines(&heads),
            &["-n", "1", rev, "--not", "--remotes"],
        )
        .is_some_and(|o| o.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wt::fixture::{repo, run, Scratch};
    use fleet_base::test_util::calls::Script;

    /// The store's answer with one MERGED PR, at `head`.
    fn merged_row(head: &str) -> String {
        format!(r#"[{{"state":"MERGED","head_sha":"{head}"}}]"#)
    }

    #[test]
    fn one_store_read_and_one_walk_make_a_scan_and_a_failed_read_makes_none() {
        let t = Scratch::new("wt-scan");
        let main = repo(&t.0);
        let m = main.to_str().unwrap().to_string();
        run(&main, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
        let head = run(&main, &["rev-parse", "HEAD"]);
        let s = Script::new();
        s.real("git ").ok("prs all", &merged_row(&head));
        let gone = t.0.join("gone").display().to_string();
        let scan = Scan::read(&[m.clone(), gone.clone()]);
        assert!(scan.read);
        assert_eq!(s.count("prs all"), 1);
        assert_eq!(
            scan.lines(),
            [
                format!("H\t{head}"),
                format!("M\t{m}"),
                format!("O\t{m}\t{head}")
            ],
            "the repo whose walk fails is left out"
        );
        drop(s);
        let s = Script::new();
        s.on("prs all", 3, "", "");
        assert!(!Scan::read(&[m]).read);
    }

    /// Pushed work HEAD does not track reads as landed only after this run's own pruned fetch. Detached,
    /// so no branch has the store asked for its PRs.
    #[test]
    fn a_pushed_branch_has_landed_only_when_this_run_fetched_its_repo() {
        let t = Scratch::new("wt-pruned");
        let main = repo(&t.0);
        let m = main.to_str().unwrap();
        run(&main, &["checkout", "--quiet", "--detach"]);
        run(&main, &["commit", "--quiet", "--allow-empty", "-m", "side"]);
        run(
            &main,
            &["push", "--quiet", "origin", "HEAD:refs/heads/side"],
        );
        let key = remote::main_checkout(m).unwrap().display().to_string();
        let mut wt = Run {
            scan: Scan {
                read: true,
                ..Scan::default()
            },
            ..Run::default()
        };
        assert!(!landed(&wt, m, "origin/main"));
        wt.fetched.insert(key.clone(), false);
        assert!(!landed(&wt, m, "origin/main"), "its fetch failed");
        wt.fetched.insert(key, true);
        assert!(landed(&wt, m, "origin/main"));
    }

    #[test]
    fn a_store_oid_is_hex_of_a_sha1_or_sha256_length() {
        assert!(is_oid(&"a".repeat(40)));
        assert!(is_oid(&"0".repeat(64)));
        assert!(!is_oid(&"a".repeat(39)));
        assert!(!is_oid(&"A".repeat(40)));
        assert!(!is_oid(&"g".repeat(40)));
    }

    #[test]
    fn a_head_in_a_merged_pr_or_past_it_by_a_clean_merge_has_nothing_only_here() {
        let t = Scratch::new("wt-merged");
        let main = repo(&t.0);
        let m = main.to_str().unwrap();
        run(&main, &["checkout", "--quiet", "-b", "work"]);
        run(&main, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
        let head = run(&main, &["rev-parse", "HEAD"]);
        assert!(
            !nothing_only_here(m, &[]),
            "a commit on no remote and in no head is work"
        );
        assert!(nothing_only_here(m, std::slice::from_ref(&head)));
        assert!(
            !nothing_only_here(m, &["f".repeat(40)]),
            "a head the repo lacks is ignored"
        );
        // A clean merge of the trunk on top of the merged head adds nothing.
        run(&main, &["checkout", "--quiet", "main"]);
        run(
            &main,
            &["commit", "--quiet", "--allow-empty", "-m", "trunk"],
        );
        run(&main, &["push", "--quiet", "origin", "main"]);
        run(&main, &["checkout", "--quiet", "work"]);
        run(&main, &["merge", "--quiet", "--no-edit", "--no-ff", "main"]);
        assert!(nothing_only_here(m, std::slice::from_ref(&head)));
        assert!(in_merged_pr(
            m,
            "",
            &head,
            &Scan {
                read: true,
                heads: vec![head.clone()],
                ..Scan::default()
            }
        ));
        run(
            &*main,
            &["commit", "--quiet", "--allow-empty", "-m", "more"],
        );
        assert!(
            !nothing_only_here(m, &[head]),
            "a plain commit past the head is work"
        );
    }

    #[test]
    fn walk_heads_feeds_only_the_heads_the_repo_holds() {
        let t = Scratch::new("wt-walk");
        let main = repo(&t.0);
        let m = main.to_str().unwrap();
        let seed = run(&*main, &["rev-parse", "HEAD"]);
        let missing = "e".repeat(40);
        let out = walk_heads(m, &[seed.clone(), missing], &[]).unwrap();
        assert_eq!(out.trim(), seed);
        assert_eq!(walk_heads(m, &[], &["--not", "--remotes"]).unwrap(), "");
    }

    #[test]
    fn a_tree_ancestor_of_its_base_or_pushed_to_its_upstream_has_landed() {
        let t = Scratch::new("wt-landed");
        let main = repo(&t.0);
        let m = main.to_str().unwrap();
        let none = Run {
            scan: Scan {
                read: true,
                ..Scan::default()
            },
            ..Run::default()
        };
        assert!(landed(&none, m, "origin/main"));
        run(
            &main,
            &["commit", "--quiet", "--allow-empty", "-m", "local"],
        );
        run(&main, &["push", "--quiet", "origin", "main"]);
        assert!(landed(&none, m, "HEAD~1"), "pushed to its upstream");
    }
}
