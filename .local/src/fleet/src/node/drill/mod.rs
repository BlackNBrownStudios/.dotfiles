//! `fleet-node drill failover|lease-page`: the two live drills of the fleet lease the human runs
//! (docs/operations/fleet-failover.md). `failover` proves another peer can hold the fleet lease and
//! pins it back; `lease-page` proves the holder-down page fires and clears on a scratch lease. Each
//! was a bash program of its own (`fleet-failover-drill`, `fleet-lease-page-drill`).

mod failover;
mod lease_page;

use super::Ctx;
use std::time::Duration;

pub(super) const USAGE: &str = "usage: fleet-node drill failover [--taker HOST] [--dry-run] | drill lease-page [--lease NAME] [--dry-run]";

/// `fleet-node drill <which> ...`'s exit code.
pub(super) fn run(c: &Ctx, args: &[String]) -> i32 {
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

/// A whole-seconds knob from the environment, `default` when unset or not a number.
fn secs(name: &str, default: i64) -> i64 {
    crate::env_i64(name, default)
}

/// Sleep `s` seconds; none for zero or less.
fn sleep_s(s: i64) {
    if s > 0 {
        std::thread::sleep(Duration::from_secs(s.unsigned_abs()));
    }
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
