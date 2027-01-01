//! What is red now, read natively: the watch, alert, failed-unit, runner, log and red-item rows
//! (live.rs), the cleanup holds (hold.rs) and reds_json with the `reds`, `skills` and `landed` verbs
//! (gather.rs). fleet-triage's pass reads them in process (triage/pass.rs).

pub(super) mod gather;
mod hold;
pub(crate) mod live;
mod settle;

use super::io;
use crate::bench::routes;
use std::path::PathBuf;

pub use gather::{cause_key, landed_verb, reds_verb, skills_verb};
pub use hold::{ci_moved, commit_paths, reds as hold_reds, Ledger};
pub use settle::{alerts_held, watch_cleared_op};

/// The queue items of the last REDS_DAYS, read once for a triage pass (`reds-queue`).
pub fn queue(now: i64) -> Result<Vec<fleet_base::json::Value>, String> {
    gather::queue_items(&io::Cache::open()?, now, super::conf::whole("REDS_DAYS")?)
}

/// A routes setting (TRIAGE_ROUTES, TRIAGE_WATCH_STATE, ...) as this run's environment gives it.
pub(super) fn set(name: &str) -> String {
    routes::setting(name, &routes::process_env).unwrap_or_default()
}

/// Sentinel's watch state directory.
pub(super) fn state() -> PathBuf {
    PathBuf::from(set("TRIAGE_WATCH_STATE"))
}
