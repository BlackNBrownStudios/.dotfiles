//! What one commit adds to another, asked of a local clone. agent-land's verdict ops and
//! fleet-sessions' validate hold read a verdict's reach by the same rules, so they live here, under
//! both tools (tests/lint-layers.py).

use agent_core::forge::remote;
use std::process::{Command, Stdio};

/// The env that reads a commit a blob:none clone lacks as absent (see `git_ok_env`).
pub const NO_LAZY_FETCH: &[(&str, &str)] = &[("GIT_NO_LAZY_FETCH", "1")];

/// `git_ok` with `env` set: `GIT_NO_LAZY_FETCH=1` reads a commit a blob:none clone lacks as
/// absent instead of lazy-fetching a pack (ar-8487).
pub fn git_ok_env(dir: &str, args: &[&str], env: &[(&str, &str)]) -> bool {
    fleet_base::status(
        Command::new("git")
            .envs(env.iter().copied())
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// GIT_NO_LAZY_FETCH=1: in a blob:none clone a missing commit reads absent instead of
/// lazy-fetching a pack (facts.sh has_commit, ar-8487).
pub fn is_ancestor(dir: &str, oid: &str, head: &str) -> bool {
    git_ok_env(
        dir,
        &["merge-base", "--is-ancestor", oid, head],
        NO_LAZY_FETCH,
    )
}

/// `head` descends from `sha` and adds to it outside the base nothing but merges, and a verdict on
/// `sha` still reads its diff: every merge is git's own (agent-land's catch_up merges the base in
/// before its validate gate reads it), or the merges, though resolved by hand, change no file `sha`
/// itself changed (ar-12200). A hand resolution that edits a reviewed file is the author's own code,
/// which a new validate item reviews (ar-11515). `base` is read only for a descendant.
pub fn adds_only_merges(clone: &str, head: &str, sha: &str, base: impl FnOnce() -> String) -> bool {
    if !is_ancestor(clone, sha, head) {
        return false;
    }
    let base = base();
    let (not_sha, not_base) = (format!("^{sha}"), format!("^{base}"));
    let args = [
        "rev-list",
        "--count",
        "--no-merges",
        head,
        &not_sha,
        &not_base,
    ];
    remote::git(clone, &args).as_deref() == Some("0")
        && (merges_clean(clone, head, sha, &base) || reviewed_files_kept(clone, head, sha, &base))
}

/// The merges between `sha` and `head` left every file a reviewer read as it was: no file `sha` changed off `base`
/// differs between `sha` and `head`, and every file that does differ is `base`'s own, so the author added none of it
/// (a conflict resolved to the PR's side keeps the review; an edit of the author's own does not). A diff that cannot
/// be read is not a keep.
pub fn reviewed_files_kept(clone: &str, head: &str, sha: &str, base: &str) -> bool {
    let Some(fork) = remote::git(clone, &["merge-base", sha, base]) else {
        return false;
    };
    let names = |from: &str, to: &str| {
        remote::git(clone, &["diff", "--name-only", "--no-renames", from, to])
    };
    let (Some(reviewed), Some(moved), Some(off_base)) =
        (names(&fork, sha), names(sha, head), names(head, base))
    else {
        return false;
    };
    let reviewed: Vec<&str> = reviewed.lines().collect();
    let off_base: Vec<&str> = off_base.lines().collect();
    !moved
        .lines()
        .any(|f| reviewed.contains(&f) || off_base.contains(&f))
}

/// Every merge `head` adds to `sha` outside `base` is git's own merge of its two parents (the tree
/// `git merge-tree --write-tree` makes), not one that resolved a conflict or carries an edit.
pub fn merges_clean(clone: &str, head: &str, sha: &str, base: &str) -> bool {
    let (not_sha, not_base) = (format!("^{sha}"), format!("^{base}"));
    let args = [
        "rev-list",
        "--merges",
        "--parents",
        head,
        &not_sha,
        &not_base,
    ];
    let Some(out) = remote::git(clone, &args) else {
        return false;
    };
    out.lines().all(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        match f[..] {
            [] => true,
            [m, p1, p2] => {
                let made = remote::git(clone, &["merge-tree", "--write-tree", p1, p2]);
                let tree = remote::git(clone, &["rev-parse", &format!("{m}^{{tree}}")]);
                made.is_some_and(|t| Some(t.lines().next().unwrap_or_default()) == tree.as_deref())
            }
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn git(d: &std::path::Path, args: &[&str]) -> String {
        let out = fleet_base::output(
            Command::new("git")
                .args([
                    "-C",
                    d.to_str().unwrap(),
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "user.name=t",
                ])
                .args(args),
        )
        .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A merge of main that stops on its conflict (git exits 1 there, which is the point).
    fn merge_conflicting(d: &std::path::Path) {
        let out = fleet_base::output(
            Command::new("git")
                .arg("-C")
                .arg(d)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(["merge", "-q", "--no-commit", "main"]),
        )
        .unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(d: &std::path::Path, file: &str, body: &str) {
        fs::write(d.join(file), body).unwrap();
        git(d, &["add", file]);
        git(d, &["commit", "-qm", file]);
    }

    /// main: a.txt; the PR branch changes pr.txt (and a.txt when `conflict`); main then changes a.txt.
    /// Returns the clone and the reviewed commit, with the PR branch checked out.
    fn repo(name: &str, conflict: bool) -> (std::path::PathBuf, String) {
        let d = std::env::temp_dir().join(format!("ancestry-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        commit(&d, "a.txt", "1\n");
        git(&d, &["checkout", "-qb", "pr"]);
        commit(&d, "pr.txt", "pr\n");
        if conflict {
            commit(&d, "a.txt", "pr side\n");
        }
        let sha = git(&d, &["rev-parse", "HEAD"]);
        git(&d, &["checkout", "-q", "main"]);
        commit(&d, "a.txt", "main side\n");
        git(&d, &["checkout", "-q", "pr"]);
        (d, sha)
    }

    fn covered(d: &std::path::Path, sha: &str) -> bool {
        adds_only_merges(d.to_str().unwrap(), "HEAD", sha, || "main".into())
    }

    #[test]
    fn a_hand_resolved_merge_that_keeps_every_reviewed_file_keeps_the_review() {
        let (d, sha) = repo("keeps", true);
        // the conflict on a.txt is resolved to the PR's side, which the review read
        merge_conflicting(&d);
        git(&d, &["checkout", "--ours", "a.txt"]);
        git(&d, &["add", "a.txt"]);
        git(&d, &["commit", "-qm", "merge main"]);
        assert!(covered(&d, &sha));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_hand_resolved_merge_that_changes_a_reviewed_file_is_reviewed_again() {
        let (d, sha) = repo("changes", true);
        merge_conflicting(&d);
        fs::write(d.join("a.txt"), "a third thing\n").unwrap();
        git(&d, &["add", "a.txt"]);
        git(&d, &["commit", "-qm", "merge main"]);
        assert!(!covered(&d, &sha));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_merge_that_carries_an_edit_the_author_added_outside_the_reviewed_files_is_reviewed_again()
    {
        let (d, sha) = repo("edit", false);
        git(&d, &["merge", "-q", "--no-commit", "main"]);
        fs::write(d.join("extra.txt"), "mine\n").unwrap();
        git(&d, &["add", "extra.txt"]);
        git(&d, &["commit", "-qm", "merge main with an edit"]);
        assert!(!covered(&d, &sha));
        let _ = fs::remove_dir_all(&d);
    }
}
