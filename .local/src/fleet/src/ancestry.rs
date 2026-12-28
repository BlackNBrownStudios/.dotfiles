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
    crate::status(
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

/// `head` descends from `sha` and adds to it outside the base nothing but git's own clean merges, so a
/// verdict on `sha` still reads its diff (agent-land's catch_up merges the base in before its validate
/// gate reads it). A merge that resolved a conflict is the author's own code, which no verdict on `sha`
/// reviewed (ar-11123). `base` is read only for a descendant.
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
    remote::git(clone, &args).as_deref() == Some("0") && merges_clean(clone, head, sha, &base)
}

/// Every merge `head` adds to `sha` outside `base` is git's own merge of its two parents (the tree
/// `git merge-tree --write-tree` makes): a fail verdict holds across such merges, and a merge that
/// resolved a conflict gets a new validate item.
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
    use crate::test_util::Scratch;

    fn git(d: &str, args: &[&str]) -> String {
        let a = ["-c", "user.name=t", "-c", "user.email=t@t", "-C", d];
        let o = crate::output(Command::new("git").args(a).args(args)).unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(d: &str, file: &str, body: &str) {
        std::fs::write(format!("{d}/{file}"), body).unwrap();
        git(d, &["add", file]);
        git(d, &["commit", "-qm", file]);
    }

    /// main and a branch from the same root, the branch having one commit (SHA, the head a verdict reviewed).
    fn repo(tag: &str, branch_body: &str, main_body: &str) -> (Scratch, String, String) {
        let s = Scratch::new(tag);
        let d = s.0.display().to_string();
        git(&d, &["init", "-q", "-b", "main"]);
        commit(&d, "f", "root\n");
        git(&d, &["checkout", "-q", "-b", "pr"]);
        commit(&d, "f", branch_body);
        let sha = git(&d, &["rev-parse", "HEAD"]);
        git(&d, &["checkout", "-q", "main"]);
        commit(&d, "f", main_body);
        git(&d, &["checkout", "-q", "pr"]);
        (s, d, sha)
    }

    #[test]
    fn a_clean_merge_of_the_base_still_reads_as_the_reviewed_head() {
        let (_s, d, sha) = repo("anc-clean", "root\nmine\n", "theirs\nroot\n");
        git(&d, &["merge", "-q", "--no-edit", "main"]);
        assert!(adds_only_merges(&d, "HEAD", &sha, || "main".into()));
    }

    #[test]
    fn a_merge_that_resolved_a_conflict_is_more_than_the_reviewed_head() {
        let (_s, d, sha) = repo("anc-conflict", "mine\n", "theirs\n");
        let m =
            crate::output(Command::new("git").args(["-C", &d, "merge", "-q", "--no-edit", "main"]))
                .unwrap();
        assert!(!m.status.success(), "the two sides must conflict");
        std::fs::write(format!("{d}/f"), "resolved\n").unwrap();
        git(&d, &["add", "f"]);
        git(
            &d,
            &["-c", "core.editor=true", "commit", "-qm", "merge main"],
        );
        assert!(!adds_only_merges(&d, "HEAD", &sha, || "main".into()));
    }
}
