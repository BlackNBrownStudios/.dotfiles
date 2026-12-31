//! dirty-mains: name every project checkout that holds changes nobody is working on.
//!
//! A change left in a main clone blocks the pull that touches it and reads to every later session as
//! someone else's work; a runtime tool writing into the tree looks the same. For each checkout in
//! project-map.json `paths`, one line naming: tracked changes (deletions included) and non-ignored
//! untracked files older than the age limit (younger is someone mid-edit), and stashes older than the
//! stash limit (every worktree of the clone shares them).
//! A checkout a live Unity editor holds (Temp/UnityLockfile plus a running editor on it, the
//! `agent-core wt editor-open` check worktree gc uses; the lockfile shows the project is loaded, not
//! only a process started there) rewrites assets as it runs, so its tree changes are an info line and
//! no trip until the editor closes; its stashes still count. A Unity project's
//! Packages/packages-lock.json is an info line too while Packages/ holds a git-ignored link (a package
//! linked in locally, like the playground's HD art): Unity records the link in the tracked lock on
//! every resolve, and the tool that links it restores the lock before a pull.
//! The Sentinel watch dirty-mains runs it; main-checkout-branch covers the branch; dirty-park sets what
//! it names aside without deleting it.
//!
//! Usage: dirty-mains [--quiet]    exit 0 clean (an info line may print), 1 something tripped, 2 map unreadable
//! Env:   DIRTY_MAINS_MAP (default ~/.config/shared-hooks/project-map.json)

use super::{branch, git_bytes, git_ok, git_text, nul_split};
use crate::wt::repo::editor_open;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const TOOL: &str = "dirty-mains";
/// A change younger than this is someone mid-edit.
const AGE_MIN: i64 = 60; // mechanism: the probe's own definition of mid-edit; the watch trips on what is older
const STASH_DAYS: i64 = 30; // mechanism: the probe's own age for a forgotten stash; dirty-park's default matches it
const LOCK: &str = "Packages/packages-lock.json";

const HELP: &str = "dirty-mains - name every project checkout that holds changes nobody is working on.\n\n\
Usage: dirty-mains [--quiet]    exit 0 clean (an info line may print), 1 something tripped, 2 map unreadable\n\
Env:   DIRTY_MAINS_MAP (default ~/.config/shared-hooks/project-map.json)";

fn mtime(p: &Path) -> Option<i64> {
    let t = fs::symlink_metadata(p).ok()?.modified().ok()?;
    let d = t.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

/// Something at or under `p` changed after `cut`: a collapsed untracked directory is young while
/// anything under it is. Symlinks are not followed.
fn young(p: &Path, cut: i64) -> bool {
    if mtime(p).is_some_and(|t| t > cut) {
        return true;
    }
    if !fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| young(&e.path(), cut))
}

/// The entries older than the age limit, or gone (a deletion has no mtime and counts).
fn old_entries(repo: &str, listing: &[String], cut: i64) -> Vec<String> {
    listing
        .iter()
        .map(|p| p.trim_end_matches('/').to_string())
        .filter(|p| !young(&Path::new(repo).join(p), cut))
        .collect()
}

/// How many entries of `<top>/Packages` are live symlinks git ignores.
fn linked_packages(top: &str) -> usize {
    fs::read_dir(Path::new(top).join("Packages"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            if e.file_name().to_string_lossy().starts_with('.') {
                return false; // the bash glob Packages/* skipped dot entries
            }
            let p = e.path();
            fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink())
                && p.exists()
                && git_ok(
                    top,
                    &[
                        "check-ignore",
                        "-q",
                        "--",
                        &format!("Packages/{}", e.file_name().to_string_lossy()),
                    ],
                    &[],
                )
        })
        .count()
}

/// The count and up to three of the lines, for a one-line report.
fn sample(lines: &[String]) -> String {
    let mut s = lines.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if lines.len() > 3 {
        s.push_str(", ...");
    }
    format!("{} ({s})", lines.len())
}

/// The checkout paths of the map, sorted: the keys of its `paths`.
fn map_paths(map: &str) -> Option<Vec<String>> {
    let v = fleet_base::json::parse(&fs::read_to_string(map).ok()?)?;
    let mut keys: Vec<String> = match v.get("paths") {
        Some(p) if !p.is_null() => p.entries().iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    };
    keys.sort();
    Some(keys)
}

/// The old tracked changes, and the info line when the lock Unity rewrites is left out of them.
fn tracked_old(repo: &str, top: &str, cut: i64) -> (Vec<String>, Option<String>) {
    let diff = git_bytes(repo, &["diff", "-z", "--name-only", "HEAD", "--"], &[])
        .or_else(|| git_bytes(repo, &["diff", "-z", "--name-only", "--cached", "--"], &[]))
        .unwrap_or_default();
    let mut tracked = old_entries(repo, &nul_split(&diff), cut);
    let mut info = None;
    if tracked.iter().any(|p| p == LOCK) {
        let links = linked_packages(top);
        if links > 0 {
            tracked.retain(|p| p != LOCK);
            info = Some(format!(
                "info: Packages/ holds {links} git-ignored package link(s) that Unity records in the lock, not counted: {LOCK}"
            ));
        }
    }
    (tracked, info)
}

/// The old non-ignored untracked files and directories.
fn untracked_old(repo: &str, cut: i64) -> Vec<String> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--exclude-standard",
        "--directory",
        "--no-empty-directory",
    ];
    let others = git_bytes(repo, &args, &[]).unwrap_or_default();
    old_entries(repo, &nul_split(&others), cut)
}

/// What one checkout says: its trips (which count toward the exit code) and info lines (which only
/// print); None when it is no clone's top or holds nothing to say.
fn report(repo: &str, now: i64) -> Option<(Vec<String>, Vec<String>)> {
    if !git_ok(repo, &["rev-parse", "--is-inside-work-tree"], &[]) {
        return None;
    }
    // A path that names a subdirectory of a clone is reported once, at the clone.
    let top = fs::canonicalize(repo).ok()?.to_string_lossy().into_owned();
    if git_text(repo, &["rev-parse", "--show-toplevel"], &[]).as_deref() != Some(top.as_str()) {
        return None;
    }
    let cut = now - AGE_MIN * 60;
    let (mut tree, mut trips, mut info) = (Vec::new(), Vec::new(), Vec::new());
    let (tracked, lock_info) = tracked_old(repo, &top, cut);
    info.extend(lock_info);
    if !tracked.is_empty() {
        tree.push(format!(
            "tracked changes older than {AGE_MIN}m: {}",
            sample(&tracked)
        ));
    }
    let untracked = untracked_old(repo, cut);
    if !untracked.is_empty() {
        tree.push(format!(
            "untracked older than {AGE_MIN}m: {}",
            sample(&untracked)
        ));
    }
    if !tree.is_empty() && Path::new(&top).join("Temp/UnityLockfile").exists() && editor_open(&top)
    {
        info.insert(0, held_line(&tree));
    } else {
        trips.append(&mut tree);
    }
    let stashes = stale_stashes(repo, now - STASH_DAYS * 86_400);
    if stashes > 0 {
        trips.push(format!("{stashes} stash(es) older than {STASH_DAYS}d"));
    }
    (!trips.is_empty() || !info.is_empty()).then_some((trips, info))
}

/// The info line for a tree a live Unity editor holds: its first two findings.
fn held_line(tree: &[String]) -> String {
    let held = format!(
        "info: a live Unity editor holds it, not counted: {}",
        tree[0]
    );
    match tree.get(1) {
        Some(second) => format!("{held}; {second}"),
        None => held,
    }
}

/// The stashes made at or before `cut`.
fn stale_stashes(repo: &str, cut: i64) -> usize {
    git_text(repo, &["stash", "list", "--format=%ct %gd"], &[])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split(' ').next()?.parse::<i64>().ok())
        .filter(|ct| *ct <= cut)
        .count()
}

fn home_tilde(path: &str) -> String {
    match crate::env_set("HOME") {
        Some(h) if path.starts_with(&h) => format!("~{}", &path[h.len()..]),
        _ => path.to_string(),
    }
}

pub fn run(args: &[String]) -> i32 {
    let quiet = match args.first().map(String::as_str) {
        Some("--quiet") => true,
        None => false,
        Some("-h" | "--help") => {
            println!("{HELP}");
            return 0;
        }
        Some(other) => return crate::die(TOOL, &format!("unknown argument: {other}")),
    };
    let map = crate::env_set("DIRTY_MAINS_MAP").unwrap_or_else(|| {
        format!(
            "{}/.config/shared-hooks/project-map.json",
            crate::env_set("HOME").unwrap_or_default()
        )
    });
    let Some(paths) = map_paths(&map) else {
        return crate::die(TOOL, &format!("cannot read the paths of {map}"));
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let mut found = 0;
    for repo in paths.iter().filter(|p| !p.is_empty()) {
        let Some((trips, info)) = report(repo, now) else {
            continue;
        };
        if !trips.is_empty() {
            found = 1;
        }
        if quiet {
            continue;
        }
        let parts: Vec<String> = trips.into_iter().chain(info).collect();
        println!(
            "{} ({}): {}",
            home_tilde(repo),
            branch(repo),
            parts.join("; ")
        );
    }
    found
}
