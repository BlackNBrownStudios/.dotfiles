//! The store ops the bash that remains calls for what the native verbs gather (core.sh `bench_store`):
//!
//! - `queue-read --now T`: kpi.sh `queue_stats`'s one JSON line; exits 1 with nothing when unreadable.
//! - `source-read --now T [--read-cache DIR]`: `source_attr`'s compact JSON; exits 1 with the reason on
//!   stderr when the sources are unreadable.
//! - `sizes-run --now T [--read-cache DIR] [--json|--check]`: `sizes_run`'s print; exits 70 when the
//!   done queue items are unreadable.
//! - `kpi-limits`: core.sh `kpi_limits`'s object.
//! - `holder-remote`: the lease holder's name, exit 1 when this machine holds it or none is known.
//! - `ingest-path --read-cache DIR`: a file holding the chain record as the holder holds it.
//! - `live-now`: the newest progress samples as `store live` shapes them (sample.sh `live_now`).
//! - `epics-read` and `epics-sample`: epics_run.rs.
//! - `prom-snapshot`, `merge-rows` and `runs-between`: throughput_run.rs.
//! - `sections-section --now T`: the scorecard's sections line (review.rs `op`).
//! - `bottleneck-section --now T`: bottleneck.rs.
//! - `ledger-counts`, `ledger-grown` and `kpi-unreadable`: ledger_run.rs; `rules`: rules_run.rs.
//! - `room-read`: the board's `<open> <days>`, then the room line (room.rs).
//! - `chain-counts` and `pipeline-read`: chain_run.rs.
//! - `chain-snapshot` and `chain-unread`: chain_verbs.rs.
//! - `models-read`, `models-section` and `unrecorded-read`: models_run.rs.

use super::io::{self, Cache};
use super::reads;
use fleet_base::call::Call;

const OPS: [&str; 8] = [
    "queue-read",
    "source-read",
    "sizes-run",
    "live-now",
    "kpi-limits",
    "holder-remote",
    "ingest-path",
    "room-read",
];

/// The op's exit code, or None for an op that is not one of these.
pub fn answer(c: &Call) -> Option<i32> {
    OPS.contains(&c.op.as_str())
        .then(|| run(c))
        .or_else(|| super::review::op(c))
        .or_else(|| super::epics_run::op(c))
        .or_else(|| super::chain_run::op(c))
        .or_else(|| super::chain_verbs::op(c))
        .or_else(|| super::reds::answer(c))
        .or_else(|| super::throughput_run::op(c))
        .or_else(|| super::bottleneck::op(c))
        .or_else(|| super::ledger_run::op(c))
        .or_else(|| super::rules_run::op(c))
        .or_else(|| super::models_run::op(c))
}

pub(super) fn cache(c: &Call) -> Result<Cache, String> {
    match c.flag("--read-cache").filter(|d| !d.is_empty()) {
        Some(d) => Ok(Cache::at(d, c.flag("--share").unwrap_or(""))),
        None => Cache::open(),
    }
}

fn now(c: &Call) -> Result<i64, String> {
    fleet_base::call::whole(c, "--now")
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
            "kpi-limits" => {
                io::out(&(reads::kpi_limits().trim_end().to_string() + "\n"));
                Ok(0)
            }
            "room-read" => {
                io::out(&super::room::lines(&cache(c)?));
                Ok(0)
            }
            "holder-remote" => Ok(match reads::holder_remote() {
                Some(h) => {
                    io::out(&h);
                    0
                }
                None => 1,
            }),
            "ingest-path" => {
                io::out(&reads::ingest_path(&cache(c)?).display().to_string());
                Ok(0)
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
