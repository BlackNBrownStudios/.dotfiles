//! The store ops the bash that remains calls for what the native verbs gather (core.sh `bench_store`):
//!
//! - `epics-read`: epics_run.rs.
//! - `prom-snapshot` and `merge-rows`: throughput_run.rs.
//! - `chain-counts` and `pipeline-read`: chain_run.rs.
//! - `kpi-now`: kpi_run.rs.
//! - `improve-live`, `improve-closes`, `improve-claim` and `improve-add`: fleet-triage's retro (src/triage/mod.rs).

use super::io::{self, Cache};
use super::reads;
use fleet_base::call::Call;
use super::io::Cache;

/// The op's exit code, or None for an op that is not one of these.
pub fn answer(c: &Call) -> Option<i32> {
    super::epics_run::op(c)
        .or_else(|| super::chain_run::op(c))
        .or_else(|| super::reds::answer(c))
        .or_else(|| super::throughput_run::op(c))
        .or_else(|| super::kpi_run::op(c))
        .or_else(|| crate::triage::op(c))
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
            "source-read" => {
                io::out(&(reads::source_attr(now(c)?, &cache(c)?)? + "\n"));
                Ok(0)
            }
            _ => {
                io::out(&super::room::lines(&cache(c)?));
                Ok(0)
            }
        }
    })();
    result.unwrap_or_else(|e| {
        eprintln!("fleet-bench: store: {e}");
        1
    })
}
