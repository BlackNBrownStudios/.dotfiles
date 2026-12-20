//! The store ops the bash that remains calls for what the native verbs gather (core.sh `bench_store`):
//!
//! - `queue-read --now T`: kpi.sh `queue_stats`'s one JSON line; exits 1 with nothing when unreadable.
//! - `source-read --now T [--read-cache DIR]`: `source_attr`'s compact JSON; exits 1 with the reason on
//!   stderr when the sources are unreadable.
//! - `sizes-run --now T [--read-cache DIR] [--json|--check]`: `sizes_run`'s print; exits 70 when the
//!   done queue items are unreadable.
//! - `live-now`: the newest progress samples as `store live` shapes them (sample.sh `live_now`).

use super::io::{self, Cache};
use super::reads;
use crate::call::Call;

const OPS: [&str; 4] = ["queue-read", "source-read", "sizes-run", "live-now"];

/// The op's exit code, or None for an op that is not one of these.
pub fn op(c: &Call) -> Option<i32> {
    OPS.contains(&c.op.as_str()).then(|| run(c))
}

fn cache(c: &Call) -> Result<Cache, String> {
    match c.flag("--read-cache").filter(|d| !d.is_empty()) {
        Some(d) => Ok(Cache::at(d)),
        None => Cache::open(),
    }
}

fn now(c: &Call) -> Result<i64, String> {
    crate::call::whole(c, "--now")
}

fn run(c: &Call) -> i32 {
    let result = (|| -> Result<i32, String> {
        match c.op.as_str() {
            "queue-read" => Ok(match reads::queue_stats(now(c)?) {
                Some(s) => {
                    io::out(&(s + "\n"));
                    0
                }
                None => 1,
            }),
            "source-read" => {
                io::out(&(reads::source_attr(now(c)?, &cache(c)?)? + "\n"));
                Ok(0)
            }
            "sizes-run" => {
                let flags: Vec<String> = ["--json", "--check"]
                    .iter()
                    .filter(|f| c.flag(f).is_some())
                    .map(|f| f.to_string())
                    .collect();
                Ok(reads::sizes_run(now(c)?, &flags, &cache(c)?))
            }
            _ => {
                io::out(&reads::live_now());
                Ok(0)
            }
        }
    })();
    result.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    })
}
