//! A `git clone` made directly under the worktree root, where a worktree belongs. gc skipped these as
//! main checkouts, so nothing ever removed one: six had sat for a month on the workstation
//! (2026-12-31). A main checkout anywhere else is never one. Removing a clone removes the whole repo
//! and not one checkout, so [`work`] asks about everything only that repo holds.

use super::merged::{self, Scan};
use super::repo::{self, Masks};
use super::state::Work;
use agent_core::forge::remote::git;
use std::fs;
use std::path::{Path, PathBuf};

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

/// Remove a [`whole_dir`] tree with everything in it but its `.git` first, so a removal that fails
/// partway leaves a repo `gc` still judges and names, never a git-less half it skips.
pub fn remove(path: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("could not remove {path}: {e}");
    for e in fs::read_dir(path).map_err(fail)?.flatten() {
        if e.file_name() == ".git" {
            continue;
        }
        let gone = if e.file_type().is_ok_and(|t| t.is_dir()) {
            fs::remove_dir_all(e.path())
        } else {
            fs::remove_file(e.path())
        };
        gone.map_err(fail)?;
    }
    fs::remove_dir_all(path).map_err(fail)
}

/// Why a bundle of `path` would not save all its work, None when it would: `wt archive` keeps such a tree.
pub fn bundle_refusal(path: &str) -> Option<String> {
    if is_root_clone(path) {
        return Some("a clone, and a bundle carries only its HEAD; push its branches".into());
    }
    repo::submodule_worktrees(path).map(|w| format!("a submodule worktree lives off it: {w}"))
}

/// Whether a clone ([`is_root_clone`]) still holds work: in its files, then in its refs, then in what
/// git ignores (the slowest, so last).
pub fn work(path: &str) -> Work {
    let held = files_held(path)
        .or_else(|| refs_held(path))
        .or_else(|| ignored_held(path));
    match held {
        Some(why) => Work::Held(format!("a clone: {why}")),
        None => Work::Safe,
    }
}

/// What the clone's directory holds that no remote does. A git call that fails holds it. A submodule's
/// own repo sits in `.git/modules`, with branches and stashes the superproject's status never shows, so
/// having one is reason enough.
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
    None
}

/// What git ignores in the clone that holds work: a `.env` or a repo of its own, at any depth outside
/// `node_modules`. git lists each wholly ignored directory once (`--directory`), and only those are walked.
fn ignored_held(path: &str) -> Option<String> {
    let args = ["ls-files", "-oi", "--exclude-standard", "--directory"];
    let Some(out) = git(path, &args) else {
        return Some("git ls-files fails".into());
    };
    let root = Path::new(path);
    out.lines().find_map(|entry| {
        let full = root.join(entry);
        let kept = match entry.strip_suffix('/') {
            Some(dir) if Path::new(dir).ends_with("node_modules") => None,
            Some(_) => kept_inside(&full),
            None => keeps_work(&full).then_some(Ok(full)),
        };
        kept.map(|k| match k {
            Ok(f) => format!(
                "it has an ignored {}",
                f.strip_prefix(root).unwrap_or(&f).display()
            ),
            Err(d) => format!(
                "cannot read the ignored {}",
                d.strip_prefix(root).unwrap_or(&d).display()
            ),
        })
    })
}

/// `f` is a `.env` (or `.env.<x>`) or a repo's `.git`.
fn keeps_work(f: &Path) -> bool {
    f.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == ".git" || n == ".env" || n.starts_with(".env."))
}

/// The first entry under `dir` that [`keeps_work`], never through a link or into `node_modules`;
/// Err with a directory it cannot read.
fn kept_inside(dir: &Path) -> Option<Result<PathBuf, PathBuf>> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            return Some(Err(d));
        };
        for e in entries.flatten() {
            let p = e.path();
            if keeps_work(&p) {
                return Some(Ok(p));
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name() != "node_modules" {
                stack.push(p);
            }
        }
    }
    None
}

/// What the clone's refs hold that no remote does: a stash, a worktree cut from it, or a commit that
/// HEAD, a branch, a tag or any other local ref reaches and neither a remote ref nor a merged PR has.
/// Remote refs count only after this run's pruned fetch (`WT_PRUNED_REPOS`), so a failed fetch holds it.
fn refs_held(path: &str) -> Option<String> {
    let git = |args: &[&str]| git(path, args);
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
        return Some("its fetch failed or did not run this run".into());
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
    let format = "--format=%(refname) %(objecttype) %(*objecttype)";
    let Some(refs) = git(&["for-each-ref", format]) else {
        return Some("git for-each-ref fails".into());
    };
    let scan = Scan::from_env();
    // Only a ref that reaches a commit can hold one, so a tag on a tree or blob is passed by. HEAD
    // too: a detached one is on no branch.
    let mut local = refs
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let (r, ty, peeled) = (f.next()?, f.next()?, f.next().unwrap_or(""));
            (!r.starts_with("refs/remotes/") && (ty == "commit" || peeled == "commit")).then_some(r)
        })
        .chain(["HEAD"]);
    let loose = local.find(|r| {
        let branch = r.strip_prefix("refs/heads/").unwrap_or("");
        !repo::submodule_pushed(path, r) && !merged::in_merged_pr(path, branch, r, &scan)
    });
    loose.map(|r| format!("{r} is on no remote and in no merged PR"))
}
