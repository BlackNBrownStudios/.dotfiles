//! `wt new`'s slots and locks. Ported from worktree-rows.sh's wt_lock, wt_slot_take, wt_slot_drop,
//! wt_slot_claimed, wt_slot_candidates and wt_next_slot (P7c, ar-12271).
//!
//! A lock and a slot claim are each a symlink whose target is the holder's pid: `symlink` is atomic and
//! carries the pid in the same step, where create-then-write leaves a window with a lock and no owner.
//! The holder is the `wt` run (`WT_SELF_PID`, the `wt` binary's own pid), not the verb, which exits at once. A
//! lock whose pid is dead (the holder was SIGKILLed past its exit trap) is taken over.

use super::{rows, state};
use agent_core::forge::remote::main_checkout;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// A pid symlink has no event to wait on, so a held lock is polled at this cadence, bounded by
/// `WT_LOCK_WAIT`. Why a wait: dispatch starts items in parallel, and two starts in one repo met the
/// repo lock, where the second died (ar-1282).
const LOCK_POLL: Duration = Duration::from_secs(1);
/// mechanism: `WT_LOCK_WAIT`'s default, seconds, an env bound and no operator row. measured: dotfiles starts queued 34s on the slot scan (ar-11782).
const LOCK_WAIT_SECS: u64 = 300;
/// A take-over guard older than this was left by a taker killed inside its three steps.
const GUARD_STALE: Duration = Duration::from_secs(60);

/// Where locks and slot claims live: `WT_LOCK_DIR`, else `$XDG_STATE_HOME/wt`.
pub(crate) fn lock_dir() -> PathBuf {
    fleet_base::env_set("WT_LOCK_DIR").map_or_else(
        || {
            PathBuf::from(
                fleet_base::env_set("XDG_STATE_HOME")
                    .unwrap_or_else(|| format!("{}/.local/state", fleet_base::var("HOME"))),
            )
            .join("wt")
        },
        PathBuf::from,
    )
}

/// The pid this run holds locks as: `WT_SELF_PID`, else the caller's.
fn me() -> String {
    fleet_base::env_set("WT_SELF_PID")
        .unwrap_or_else(|| std::os::unix::process::parent_id().to_string())
}

/// Whether `pid` runs: by /proc where there is one, else `kill -0` (the mac-mini has no /proc).
fn alive(pid: &str) -> bool {
    let proc = Path::new("/proc");
    if proc.join("self").exists() {
        return agent_core::live::pid_alive(proc, pid, None);
    }
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && fleet_base::status(std::process::Command::new("kill").args(["-0", pid]))
            .is_ok_and(|s| s.success())
}

fn holder(link: &Path) -> String {
    fs::read_link(link)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Take the lock at `path`, waiting up to `WT_LOCK_WAIT` seconds while a live process holds it.
pub fn lock(path: &Path) -> bool {
    let wait = fleet_base::env_set("WT_LOCK_WAIT")
        .and_then(|w| w.parse().ok())
        .unwrap_or(LOCK_WAIT_SECS);
    let end = Instant::now() + Duration::from_secs(wait);
    let me = me();
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_err() {
            return false;
        }
    }
    loop {
        if symlink(&me, path).is_ok() {
            return true;
        }
        let pid = holder(path);
        if pid.is_empty() || !alive(&pid) {
            let _ = fs::remove_file(path);
            if symlink(&me, path).is_ok() {
                return true;
            }
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(LOCK_POLL);
    }
}

/// Let go of the lock or claim at `path` when this run holds it; another's stays.
pub fn unlock(path: &Path) {
    if holder(path) == me() {
        let _ = fs::remove_file(path);
    }
}

/// The repo's `wt new` lock.
pub fn repo_lock_path(repo: &str) -> PathBuf {
    lock_dir().join(format!("new-{repo}.lock"))
}

/// The claim on slot `name`.
pub fn claim_path(name: &str) -> PathBuf {
    lock_dir().join(format!("slot-{name}.claim"))
}

/// Take the claim on slot `name` for this run: false while another live process holds it, or another
/// taker is taking over a dead one. A symlink without replace is the atomic step, so of two takers one
/// gets it. Taking over a dead claim is a read, a remove and a link, so it runs inside a directory
/// guard: without one, two takers that both read the dead pid could each remove and link, and the
/// second's remove dropped the first's new claim, leaving both holding it.
pub fn slot_take(name: &str) -> bool {
    let claim = claim_path(name);
    let guard = PathBuf::from(format!("{}.take", claim.display()));
    let me = me();
    let _ = fs::create_dir_all(lock_dir());
    if symlink(&me, &claim).is_ok() {
        return true;
    }
    let pid = holder(&claim);
    if pid == me {
        return true;
    }
    if !pid.is_empty() && alive(&pid) {
        return false;
    }
    let stale = fs::metadata(&guard)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() > GUARD_STALE);
    if stale {
        let _ = fs::remove_dir(&guard);
    }
    if fs::create_dir(&guard).is_err() {
        return false;
    }
    let pid = holder(&claim);
    let mut taken = false;
    if pid.is_empty() || !alive(&pid) {
        let _ = fs::remove_file(&claim);
        taken = symlink(&me, &claim).is_ok();
    }
    let _ = fs::remove_dir(&guard);
    taken
}

/// Another live process than this run holds the claim on slot `name`.
pub fn slot_claimed(name: &str) -> bool {
    let pid = holder(&claim_path(name));
    !pid.is_empty() && pid != me() && alive(&pid)
}

/// The cut `<repo>-agent-N` slots under the worktree root, lowest first.
fn cut_slots(root: &str, repo: &str) -> Vec<u64> {
    let prefix = format!("{repo}-agent-");
    let mut n: Vec<u64> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let tail = name.strip_prefix(&prefix)?;
            (!tail.starts_with('0') && tail.bytes().all(|b| b.is_ascii_digit()))
                .then(|| tail.parse().ok())?
        })
        .collect();
    n.sort_unstable();
    n.dedup();
    n
}

/// The cut agent-N slots of `main` that pass `reap-reason` now, lowest first. Run before the repo lock:
/// it is most of the pick (dotfiles at load 20, 56 slots: 34s, of which 14s was a tmux has-session per
/// slot per server, and starts queued on the lock failed past `WT_LOCK_WAIT`, ar-11782). One store read
/// and one walk of its heads serve the scan, warmed at the first slot that reaches the work check. A live
/// session pins its slot either way, and one read of the live names answers that for every slot, before
/// the work check, which is ~1s a slot on a repo with a 150k-file submodule.
pub fn candidates(repo: &str, main: &str) -> Vec<u64> {
    let root = rows::root();
    let scan_file = std::env::temp_dir().join(format!("wt-scan.{}", std::process::id()));
    let _ = fs::remove_file(&scan_file);
    std::env::set_var("WT_SCAN_FILE", &scan_file);
    let live = state::live_sessions();
    let mut out = Vec::new();
    for n in cut_slots(&root, repo) {
        let name = format!("{repo}-agent-{n}");
        let path = format!("{root}/{name}");
        let owned = main_checkout(&path).is_some_and(|o| o.to_string_lossy() == main);
        if live.contains(&name) || slot_claimed(&name) || !owned {
            continue;
        }
        if fs::metadata(&scan_file).map_or(true, |m| m.len() == 0) {
            let _ = super::merged::warm(&scan_file.to_string_lossy(), &[main.to_string()]);
        }
        if state::reap_reason(&path).is_none() {
            out.push(n);
        }
    }
    let _ = fs::remove_file(&scan_file);
    out
}

/// `N` and whether it is a recycle, for the agent-N that `new` takes: the lowest idle one, else the
/// lowest free number. Numbers have no ceiling.
///
/// Recycle: the directory is a worktree of this repo and `reap-reason` passes (clean, landed, no
/// session, no pane), the predicate that would let `gc` delete it, so reusing it loses nothing deleting
/// it would not. Without this, a session killed any way but `wt done` pins its slot forever and N
/// ratchets (unity-core-playground reached agent-15 with eight of those idle).
///
/// Fresh: the directory is gone and no session or claim holds the name. A branch left from an earlier
/// cut does not pin the slot: every cut starts on a new name, and `wt gc` prunes the merged ones.
///
/// Recycle beats fresh, whatever the numbers: a fresh slot is a full checkout with cold build state, on
/// unity-core-playground the freeze Prefix+F was known for plus a Unity reimport, and it took hole 15
/// while 20 and 27 sat idle. `cands` is [`candidates`]' list, taken BEFORE the repo lock; only the
/// occupied half of the reap check runs again here, under it (ar-11782).
pub fn next_slot(repo: &str, main: &str, cands: &[u64]) -> (u64, bool) {
    let root = rows::root();
    for &n in cands {
        let path = format!("{root}/{repo}-agent-{n}");
        // Between the list and the lock another `wt new` can claim the slot, or a session or a pane
        // can open in it; that is the occupied half. The work half changes only by someone working in
        // the tree, who is in that half too.
        if Path::new(&path).is_dir() && state::occupied_reason(&path).is_none() {
            return (n, true);
        }
    }
    // A live session pins its slot even with the directory gone: its worktree can be removed out from
    // under it, and handing the slot out again landed the new worktree in the OLD session.
    let live = state::live_sessions();
    let mut n = 1;
    loop {
        let name = format!("{repo}-agent-{n}");
        let path = format!("{root}/{name}");
        if !Path::new(&path).exists() && !slot_claimed(&name) && !live.contains(&name) {
            // With no session, a hold that outlived its directory is dropped: `rm -rf` or a husk reap
            // leaves the entry, and `prune` skips a locked one. An unlocked entry (a reap killed after
            // its unlock) is dropped too, or `git worktree add` refuses the path (ar-5133).
            super::git_ok(main, &["worktree", "unlock", &path]);
            super::git_ok(main, &["worktree", "remove", &path]);
            return (n, false);
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_drops_only_its_own_link() {
        let d = std::env::temp_dir().join(format!("wt-slots-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let theirs = d.join("theirs.lock");
        // pid 1 is alive and is not this run.
        std::os::unix::fs::symlink("1", &theirs).unwrap();
        unlock(&theirs);
        assert!(theirs.symlink_metadata().is_ok());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn lock_names_are_per_repo_and_per_slot() {
        assert!(repo_lock_path("platform").ends_with("new-platform.lock"));
        assert!(claim_path("platform-agent-2").ends_with("slot-platform-agent-2.claim"));
    }
}
