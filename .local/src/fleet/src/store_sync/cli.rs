//! `store-sync`'s command line: the store, then a verb (a sync by default).

use super::engine::{close_inherited, die, Exit, Run, R};
use super::{drivers, renumber};

/// git's own auto gc threshold, which `gc` runs at while it turns auto gc off for every other git.
const GC_AUTO: &str = "6700"; // mechanism: git's default threshold, not an operator choice
/// The delta search holds a window of whole objects per thread, and git's defaults are a thread per core and no window
/// limit: 24 threads held 4.1G, and the OOM killer took the gc on a 6G slice (ar-13296). Measured on that 4G store with
/// 27k loose objects: 3.9G anon at the defaults, 0.8G with these, in 75s instead of 39s.
const GC_BOUNDS: [&str; 4] = ["-c", "pack.threads=2", "-c", "pack.windowMemory=256m"]; // mechanism: the memory bound store-gc.service's MemoryMax rests on

/// The `store-sync` binary: its exit code.
pub fn run(args: &[String]) -> i32 {
    close_inherited();
    // A sync's git reads never take the index lock a writer may want.
    fleet_base::exported::set("GIT_OPTIONAL_LOCKS", "0");
    match main(args) {
        Ok(rc) | Err(Exit(rc)) => rc,
    }
}

fn main(args: &[String]) -> R<i32> {
    let (mut name, mut rest) = ("agent".to_string(), Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--store" {
            name = it
                .next()
                .ok_or_else(|| die("--store needs agent or notes"))?
                .clone();
        } else {
            rest.push(a.clone());
        }
    }
    let mut run = Run::new(&name)?;
    let verb = rest.first().map(String::as_str).unwrap_or("");
    let tail = rest.get(1..).unwrap_or_default();
    match verb {
        "-h" | "--help" => {
            print!("{}", include_str!("usage.txt"));
            Ok(0)
        }
        v if v.starts_with("merge-") => {
            let a: Vec<&str> = tail.iter().map(String::as_str).collect();
            drivers::run(&run.ctx, v, &a)
                .ok_or_else(|| die(&format!("unknown merge driver {v} (try --help)")))
        }
        "follow-renumbered" => {
            let a: Vec<&str> = tail.iter().map(String::as_str).collect();
            Ok(renumber::follow_named(&run.ctx, &a))
        }
        "join" => run.cmd_join(tail),
        "fresh" => run.cmd_fresh(tail),
        "gc" => gc(&run, tail),
        _ => run.cmd_sync(&rest),
    }
}

/// `store-sync gc`: turn git's auto gc off in this clone, so no sync's git starts a detached gc that holds the sync
/// lock (ar-10933), then run gc --auto in the foreground (store-gc.timer).
fn gc(run: &Run, args: &[String]) -> R<i32> {
    if !args.is_empty() {
        return Err(die("gc takes no arguments"));
    }
    if !run.ctx.store.join(".git").is_dir() {
        return Ok(0);
    }
    let store = run.store();
    for (k, v) in [("gc.auto", "0"), ("maintenance.auto", "false")] {
        if run.out(&["config", "--get", k]).as_deref() != Some(v) && !run.ok(&["config", k, v]) {
            eprintln!("store-sync: could not set {k} in {store}, so auto gc stays on");
            return Ok(1);
        }
    }
    let at = format!(
        "gc.auto={}",
        fleet_base::env_set("STORE_SYNC_GC_AUTO").unwrap_or_else(|| GC_AUTO.into())
    );
    let mut c = run.g();
    c.args(["-c", &at, "-c", "gc.autoDetach=false"])
        .args(GC_BOUNDS)
        .args(["gc", "--auto", "--quiet"]);
    if !fleet_base::status(&mut c).is_ok_and(|s| s.success()) {
        eprintln!("store-sync: git gc failed in {store}");
        return Ok(1);
    }
    Ok(0)
}
