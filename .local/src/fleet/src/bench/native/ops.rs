//! The store ops the bash that remains calls for what the native verbs gather (core.sh `bench_store`):
//!
//! - `epics-read`: epics_run.rs.
//! - `prom-snapshot` and `merge-rows`: throughput_run.rs.
//! - `chain-counts` and `pipeline-read`: chain_run.rs.
//! - `kpi-now`: kpi_run.rs.
//! - `improve-live`, `improve-closes`, `improve-claim` and `improve-add`: fleet-triage's retro (src/triage/mod.rs).

use super::io::Cache;
use fleet_base::call::Call;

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
