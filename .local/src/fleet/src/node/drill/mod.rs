//! `fleet-node drill failover|lease-page`: the two live drills of the fleet lease the human runs
//! (docs/operations/fleet-failover.md). `failover` proves another peer can hold the fleet lease and
//! pins it back; `lease-page` proves the holder-down page fires and clears on a scratch lease. Each
//! was a bash program of its own (`fleet-failover-drill`, `fleet-lease-page-drill`).

mod failover;
mod lease_page;

use super::Ctx;
use fleet_base::signals::{self, SIGHUP, SIGINT, SIGTERM};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::time::Duration;

pub(super) const USAGE: &str = "usage: fleet-node drill failover [--taker HOST] [--dry-run] | drill lease-page [--lease NAME] [--dry-run]";

/// `fleet-node drill <which> ...`'s exit code.
pub(super) fn run(c: &Ctx, args: &[String]) -> i32 {
    // A Ctrl-C or hangup is only recorded: the drill unwinds at its next wait, so its Drop still
    // pins the lease back and cleans up, as the bash's `trap cleanup EXIT` did.
    signals::catch(&[SIGHUP, SIGINT, SIGTERM]);
    let rc = catch_unwind(AssertUnwindSafe(|| which(c, args)));
    signals::caught().map_or_else(|| rc.unwrap_or_else(|p| resume_unwind(p)), |n| 128 + n)
}

fn which(c: &Ctx, args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("failover") => failover::run(c, &args[1..]),
        Some("lease-page") => lease_page::run(c, &args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// Sleep `s` seconds (none for zero or less), then unwind when a signal was caught.
fn sleep_s(s: i64) {
    signals::sleep(Duration::from_secs(s.max(0).unsigned_abs()));
    signals::stop_if_caught();
}

/// A drill's flags: `<value_flag> V` and `--dry-run`. Err is the exit code: 0 after `--help`, 2 on a
/// usage error.
fn flags(
    args: &[String],
    value_flag: &str,
    help: &str,
    usage: &str,
) -> Result<(Option<String>, bool), i32> {
    let (mut val, mut dry, mut it) = (None, false, args.iter());
    while let Some(a) = it.next() {
        match (a.as_str(), it.as_slice().first()) {
            ("--dry-run", _) => dry = true,
            ("-h" | "--help", _) => {
                print!("{help}");
                return Err(0);
            }
            (f, Some(v)) if f == value_flag => {
                val = Some(v.clone());
                it.next();
            }
            _ => {
                eprintln!("{usage}");
                return Err(2);
            }
        }
    }
    Ok((val, dry))
}
