//! `store-sync gc`: the clone's git gc, run by store-gc.timer in a unit of its own. git's auto gc used to start
//! from any commit, fetch or merge in the store, detached but still in its caller's cgroup. Inside
//! agentctl@sentinel.service, under its 1G memory.high, pack-objects stalled about 58% of the time for over 7
//! minutes, host memory PSI hit 25% and fleet-assess held the fleet with 59% of RAM free (ar-12237). So this
//! pass turns auto gc off in the clone's config, which every git there reads (gc.auto=0, and
//! maintenance.auto=false for the maintenance tasks newer git runs in its place), and then runs the same
//! gc --auto check in the foreground. It passes NO_DETACHED_EXPIRE, so this gc expires no reflog and so takes
//! no HEAD.lock outside the sync lock; the timer's sync expires the reflog under that lock (tidy_git_dir). A
//! failure fails the unit, which the systemd-user-failed watch pages.

use super::Ctx;
use crate::store_remote::NO_DETACHED_EXPIRE;
use agent_core::forge::remote::git_cmd;
use std::process::{Command, Stdio};

/// git's own gc.auto default: gc --auto packs once about this many loose objects pile up. Tests lower it
/// (STORE_SYNC_GC_AUTO).
const GC_AUTO: &str = "6700"; // mechanism: git's default threshold, not an operator choice
/// The delta search holds a window of whole objects per thread, and git's defaults are a thread per core and no
/// window limit: 24 threads held 4.1G, and the OOM killer took the gc on a 6G slice (ar-13296). Measured on that
/// 4G store with 27k loose objects: 3.9G anon at the defaults, 0.8G with these, in 75s instead of 39s.
// mechanism: the memory bound store-gc.service's MemoryMax rests on
const GC_BOUNDS: [&str; 4] = ["-c", "pack.threads=2", "-c", "pack.windowMemory=256m"];

pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    (verb == "gc").then(|| {
        if !args.is_empty() {
            eprintln!("store-sync: gc takes no arguments");
            return 2;
        }
        gc(ctx)
    })
}

/// A git in the store with NO_DETACHED_EXPIRE, stdin closed, as the engine's `g`.
fn g(ctx: &Ctx) -> Command {
    let mut c = git_cmd(&ctx.store, &NO_DETACHED_EXPIRE);
    c.stdin(Stdio::null());
    c
}

fn gc(ctx: &Ctx) -> i32 {
    if !ctx.store.join(".git").is_dir() {
        return 0; // no clone on this machine, so nothing to gc
    }
    for (k, v) in [("gc.auto", "0"), ("maintenance.auto", "false")] {
        let now = fleet_base::stdout_of(g(ctx).args(["config", "--get", k]));
        if now.as_deref() == Some(v) {
            continue;
        }
        if !fleet_base::status(g(ctx).args(["config", k, v])).is_ok_and(|s| s.success()) {
            eprintln!(
                "store-sync: could not set {k} in {}, so auto gc stays on",
                ctx.store.display()
            );
            return 1;
        }
    }
    let auto = format!("gc.auto={}", crate::var_or("STORE_SYNC_GC_AUTO", GC_AUTO));
    let ok = fleet_base::status(
        g(ctx)
            .args(["-c", &auto, "-c", "gc.autoDetach=false"])
            .args(GC_BOUNDS)
            .args(["gc", "--auto", "--quiet"]),
    )
    .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("store-sync: git gc failed in {}", ctx.store.display());
        return 1;
    }
    0
}
