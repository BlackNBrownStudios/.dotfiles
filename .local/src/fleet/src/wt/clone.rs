//! A `git clone` made directly under the worktree root, where a worktree belongs. gc skipped these as
//! main checkouts, so nothing ever removed one: six had sat for a month on the workstation
//! (2026-12-31). A main checkout anywhere else is never one. Removing a clone removes the whole repo
//! and not one checkout, so [`work`] asks about everything only that repo holds.

use super::merged::{self, Scan};
use super::repo::{self, Masks};
use super::state::Work;
use std::fs;
use std::path::Path;

/// `path` is a repo of its own sitting directly under the worktree root.
pub fn is_root_clone(path: &str) -> bool {
    let (Ok(p), Ok(root)) = (
        fs::canonicalize(path),
        fs::canonicalize(super::rows::root()),
    ) else {
        return false;
    };
    p.parent() == Some(root.as_path())
        && p.join(".git").is_dir()
        && agent_core::forge::remote::main_checkout(path)
            .and_then(|m| fs::canonicalize(m).ok())
            .is_some_and(|m| m == p)
}

/// What `path` is when removing it is a plain `rm -rf`, since git holds no worktree entry for it: a husk or
/// a clone under the root. None for a linked worktree, and for a main checkout anywhere else. It says
/// nothing about the work in it: `reap` asks [`super::state::work_reason`] first.
pub fn whole_dir(path: &str) -> Option<String> {
    if repo::is_husk(path) {
        return Some("no git, tool caches only".into());
    }
    is_root_clone(path).then(|| "a clone, its work landed or pushed".into())
}

/// Why a bundle of `path` would not save all its work, None when it would: `wt archive` keeps such a tree.
pub fn bundle_refusal(path: &str) -> Option<String> {
    if is_root_clone(path) {
        return Some("a clone, and a bundle carries only its HEAD; push its branches".into());
    }
    repo::submodule_worktrees(path).map(|w| format!("a submodule worktree lives off it: {w}"))
}

/// Whether a clone ([`is_root_clone`]) still holds work: in its files, then in its refs.
pub fn work(path: &str) -> Work {
    match files_held(path).or_else(|| refs_held(path)) {
        Some(why) => Work::Held(format!("a clone: {why}")),
        None => Work::Safe,
    }
}

/// What the clone's directory holds that no remote does. A git call that fails holds it. A submodule's
/// own repo sits in `.git/modules`, with branches and stashes the superproject's status never shows, so
/// having one is reason enough. An ignored `.env` counts at any depth, outside `node_modules`.
fn files_held(path: &str) -> Option<String> {
    match repo::dirty_count(path, &Masks::default()) {
        Err(e) => return Some(format!("git status fails: {e}")),
        Ok(n) if n > 0 => return Some(format!("dirty ({n} uncommitted)")),
        Ok(_) => {}
    }
    let p = Path::new(path);
    let filled = |(_, sub): &(String, String)| p.join(sub).join(".git").exists();
    if p.join(".git/modules").exists() || repo::submodule_list(path).iter().any(filled) {
        return Some("it holds submodule repos".into());
    }
    let env = [
        "ls-files",
        "-oi",
        "--exclude-standard",
        "--",
        ":(glob)**/.env",
        ":(glob)**/.env.*",
        ":(exclude,glob)**/node_modules/**",
    ];
    match super::git(path, &env) {
        None => Some("git ls-files fails".into()),
        Some(out) => out.lines().next().map(|f| format!("it has an ignored {f}")),
    }
}

/// What the clone's refs hold that no remote does: a stash, a worktree cut from it, or a commit that
/// HEAD, a branch, a tag or any other local ref reaches and neither a remote ref nor a merged PR has.
/// Remote refs count only after this run's pruned fetch (`WT_PRUNED_REPOS`), so a failed fetch holds it.
fn refs_held(path: &str) -> Option<String> {
    let git = |args: &[&str]| super::git(path, args);
    match git(&["stash", "list"]) {
        None => return Some("git stash list fails".into()),
        Some(s) if !s.is_empty() => return Some("it has a stash".into()),
        Some(_) => {}
    }
    let Some(trees) = git(&["worktree", "list", "--porcelain"]) else {
        return Some("git worktree list fails".into());
    };
    let mut trees = trees.lines().filter_map(|l| l.strip_prefix("worktree "));
    if let Some(w) = trees.nth(1) {
        return Some(format!("a worktree lives off it: {w}"));
    }
    let main = agent_core::forge::remote::main_checkout(path).map(|m| m.display().to_string());
    let pruned = fleet_base::var("WT_PRUNED_REPOS");
    if !main.is_some_and(|m| pruned.lines().any(|l| l == m)) {
        return Some("not fetched this run".into());
    }
    // One walk clears most clones; only one that finds a commit asks ref by ref.
    let local = [
        "rev-list",
        "-n1",
        "--exclude=refs/remotes/*",
        "--all",
        "HEAD",
        "--not",
        "--remotes",
    ];
    match git(&local) {
        None => return Some("git rev-list fails".into()),
        Some(o) if o.is_empty() => return None,
        Some(_) => {}
    }
    let Some(refs) = git(&["for-each-ref", "--format=%(refname)"]) else {
        return Some("git for-each-ref fails".into());
    };
    let scan = Scan::from_env();
    // HEAD too: a detached one is on no branch.
    let mut local = refs
        .lines()
        .filter(|r| !r.starts_with("refs/remotes/"))
        .chain(["HEAD"]);
    let loose = local.find(|r| {
        let branch = r.strip_prefix("refs/heads/").unwrap_or("");
        !repo::submodule_pushed(path, r) && !merged::in_merged_pr(path, branch, r, &scan)
    });
    loose.map(|r| format!("{r} is on no remote and in no merged PR"))
}
