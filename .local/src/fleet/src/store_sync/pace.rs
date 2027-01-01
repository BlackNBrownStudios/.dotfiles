//! `agent-core store-sync pace`: whether a background `--now` sync goes now, after a wait, or not at all.
//!
//! Every write to the agent store starts one (`--now --bg`), and on a busy fleet they ran back to back: 18,779 commits
//! in 24 h on 2026-12-31, over two thirds of them these syncs and the merges they cause on the other host (ar-13273).
//! So a host commits its coordination paths at most once per [`PACE_S`] this way. One sync holds `.sync/pace-wait`
//! while it waits out the pace, and a write that finds it held leaves itself to that sync, whose commit is still ahead.
//! It looks again after each wait: a commit made meanwhile (a foreground `--now`, a `fresh`) carried every write
//! before it, so no write waits longer than the pace. A write another machine waits on ([`URGENT`]) is never held.

use super::Ctx;
use agent_core::files::{flock_polled, Mode};
use std::time::Duration;

/// The least seconds between two background coordination commits on one host.
/// mechanism: a rate limit; measured: 2026-12-31 replayed at 60 s makes 1,875 of these where 7,194 were made, 120 s 1,092.
const PACE_S: i64 = 60;
/// mechanism: the verb's answer "a sync already waiting carries this write"; store-sync's sync_lock reads it.
const CARRIED: i32 = 10;
/// The paths a caller on another machine waits on while it polls: a watch request's answer, and a hold.
const URGENT: [&str; 2] = ["watch-requests", "holds"];
/// The modes whose commit carries every coordination path ("local edits before merging" carries only some).
const CARRYING: [&str; 4] = ["now", "fresh", "all", "bulk"];

/// The verb `pace`: 0 to sync now, [`CARRIED`] to leave the write to the sync that waits.
pub fn run(ctx: &Ctx, verb: &str, rest: &[&str]) -> Option<i32> {
    (verb == "pace" && rest.is_empty()).then(|| {
        let pace = crate::env_set("STORE_SYNC_PACE_S")
            .and_then(|s| s.parse().ok())
            .unwrap_or(PACE_S);
        pace_for(ctx, pace, fleet_base::clock::now, |s| {
            std::thread::sleep(Duration::from_secs(s))
        })
    })
}

/// [`run`] with the pace, the clock and the wait given. The wait is the rate limit itself: it ends at a time the last
/// commit fixes, so there is no event to wait on, and it runs again only when a commit made meanwhile carried every
/// write so far. A lock that cannot be made lets the sync go unpaced.
fn pace_for(ctx: &Ctx, pace: i64, now: impl Fn() -> i64, wait: impl Fn(u64)) -> i32 {
    if ctx.name != "agent" || pace <= 0 || urgent(ctx) {
        return 0;
    }
    let open = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(ctx.sync_dir.join("pace-wait"));
    let Ok(file) = open else { return 0 };
    let lock = match flock_polled(file, Mode::Exclusive, 0) {
        Ok(Some(f)) => f,
        Ok(None) => return CARRIED,
        Err(_) => return 0,
    };
    loop {
        let at = now();
        match left(last_carrying(ctx, at - pace), at, pace) {
            0 => break,
            s => wait(s),
        }
    }
    // By name, not by the drop: a child another thread has forked and not yet exec'd holds a copy of the descriptor,
    // and only an unlock frees the lock for every copy. lossy: the drop is then the release.
    let _ = lock.unlock();
    0
}

/// A write under [`URGENT`] is not committed yet.
fn urgent(ctx: &Ctx) -> bool {
    let mut args = vec!["status", "--porcelain", "--"];
    args.extend(URGENT);
    ctx.text(&args, None).is_some_and(|s| !s.is_empty())
}

/// When this host last committed every coordination path, when that is after `since`.
fn last_carrying(ctx: &Ctx, since: i64) -> Option<i64> {
    let since = format!("--since=@{since}");
    let log = ctx.text(
        &["log", "--no-merges", &since, "--format=%ct %s", "HEAD"],
        None,
    )?;
    log.lines().find_map(|l| carrying(l, &ctx.host))
}

/// The time on a `<epoch> <subject>` line, when the subject is a [`CARRYING`] commit of `host`.
fn carrying(line: &str, host: &str) -> Option<i64> {
    let (at, subject) = line.split_once(' ')?;
    let rest = subject.strip_prefix(host)?.strip_prefix(" store-sync ")?;
    let mode = rest.split(' ').next()?;
    CARRYING.contains(&mode).then(|| at.parse().ok())?
}

/// Seconds until `pace` has passed since `last`; none for a commit in the future, which a clock moved back leaves.
fn left(last: Option<i64>, now: i64, pace: i64) -> u64 {
    last.filter(|l| *l <= now)
        .map_or(0, |l| (l + pace - now).max(0)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::{command, git, run as run_git};
    use fleet_base::test_util::Scratch;
    use std::cell::{Cell, RefCell};
    use std::os::fd::{BorrowedFd, OwnedFd};
    use std::path::Path;

    const T: i64 = 1_798_700_000;

    /// A store with one commit of `subject` at `at`, and its Ctx for host `h`.
    fn store(dir: &Path, subject: &str, at: i64) -> Ctx {
        git(dir, &["init", "-q"]);
        commit(dir, subject, at);
        Ctx {
            store: dir.to_path_buf(),
            sync_dir: dir.join(".git"),
            host: "h".into(),
            name: "agent".into(),
        }
    }

    fn commit(dir: &Path, subject: &str, at: i64) {
        let date = format!("@{at} +0000");
        run_git(
            command(dir, &["commit", "-q", "--allow-empty", "-m", subject])
                .env("GIT_COMMITTER_DATE", &date)
                .env("GIT_AUTHOR_DATE", &date),
        );
    }

    /// The answer and each wait, on a clock the waits move.
    fn paced(ctx: &Ctx, at: i64, on_wait: impl Fn(i64)) -> (i32, Vec<u64>) {
        let (clock, waits) = (Cell::new(at), RefCell::new(vec![]));
        let rc = pace_for(
            ctx,
            60,
            || clock.get(),
            |s| {
                waits.borrow_mut().push(s);
                clock.set(clock.get() + s as i64);
                on_wait(clock.get());
            },
        );
        (rc, waits.into_inner())
    }

    #[test]
    fn a_line_counts_only_for_this_hosts_carrying_commits() {
        let day = "2026-12-31_10:00:00";
        for m in CARRYING {
            assert_eq!(carrying(&format!("5 h store-sync {m} {day}"), "h"), Some(5));
        }
        for s in [
            "h store-sync local edits before merging",
            "h2 store-sync now x",
            "g store-sync now x",
            "h other now x",
        ] {
            assert_eq!(carrying(&format!("5 {s}"), "h"), None, "{s}");
        }
    }

    #[test]
    fn the_wait_ends_a_pace_after_the_last_commit_and_survives_a_clock_moved_back() {
        assert_eq!(left(None, 100, 60), 0);
        assert_eq!(left(Some(90), 100, 60), 50);
        assert_eq!(left(Some(40), 100, 60), 0);
        assert_eq!(left(Some(9_000), 100, 60), 0);
    }

    #[test]
    fn a_sync_waits_out_the_pace_and_again_after_a_commit_made_meanwhile() {
        let t = Scratch::new("pace-wait");
        let ctx = store(&t.0, "h store-sync now x", T);
        assert_eq!(paced(&ctx, T + 60, |_| ()), (0, vec![]));
        assert_eq!(paced(&ctx, T + 20, |_| ()), (0, vec![40]));
        let once = Cell::new(true);
        let renew = |at| {
            if once.replace(false) {
                commit(&t.0, "h store-sync fresh x", at - 10);
            }
        };
        assert_eq!(paced(&ctx, T + 20, renew), (0, vec![40, 50]));
    }

    /// This process's own copy of the open lock file, as a forked child holds one until it execs.
    fn copy_of_lock(ctx: &Ctx) -> OwnedFd {
        let path = ctx.sync_dir.join("pace-wait").canonicalize().unwrap();
        let fd = std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .find(|e| std::fs::read_link(e.path()).is_ok_and(|l| l == path))
            .and_then(|e| e.file_name().to_str()?.parse::<i32>().ok())
            .expect("the lock is open");
        // SAFETY: pace_for holds the lock file open for the whole wait this is called from.
        unsafe { BorrowedFd::borrow_raw(fd) }
            .try_clone_to_owned()
            .unwrap()
    }

    #[test]
    fn a_finished_wait_frees_the_lock_while_a_forked_child_still_holds_a_copy() {
        let t = Scratch::new("pace-copy");
        let ctx = store(&t.0, "h store-sync now x", T);
        let copy = RefCell::new(None);
        let keep = |_| *copy.borrow_mut() = Some(copy_of_lock(&ctx));
        assert_eq!(paced(&ctx, T + 20, keep), (0, vec![40]));
        assert!(copy.borrow().is_some());
        assert_eq!(paced(&ctx, T + 20, |_| ()), (0, vec![40]));
    }

    #[test]
    fn a_write_beside_a_waiting_sync_is_left_to_it_unless_it_is_urgent() {
        let t = Scratch::new("pace-held");
        let ctx = store(&t.0, "h store-sync now x", T);
        let held = agent_core::files::flock(&ctx.sync_dir.join("pace-wait")).unwrap();
        assert_eq!(paced(&ctx, T + 20, |_| ()), (CARRIED, vec![]));
        std::fs::create_dir(t.0.join("holds")).unwrap();
        std::fs::write(t.0.join("holds/dispatch"), "x").unwrap();
        assert_eq!(paced(&ctx, T + 20, |_| ()), (0, vec![]));
        drop(held);
    }

    #[test]
    fn the_notes_store_and_a_zero_pace_go_at_once() {
        let t = Scratch::new("pace-off");
        let mut ctx = store(&t.0, "h store-sync now x", T);
        assert_eq!(pace_for(&ctx, 0, || T, |_| panic!("waited")), 0);
        ctx.name = "notes".into();
        assert_eq!(pace_for(&ctx, 60, || T, |_| panic!("waited")), 0);
    }
}
