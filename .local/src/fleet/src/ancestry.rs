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

/// `head` descends from `sha` and adds to it outside the base nothing but git's own merges, so a
/// verdict on `sha` still reads its diff (agent-land's catch_up merges the base in before its validate
/// gate reads it). A merge the author resolved by hand is their own code, which a new validate item
/// reviews (ar-11515). `base` is read only for a descendant.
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
