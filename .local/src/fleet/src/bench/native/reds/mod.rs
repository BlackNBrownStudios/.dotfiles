//! What is red now, read natively: the watch, alert, failed-unit, runner, log and red-item rows
//! (live.rs), the cleanup holds (hold.rs) and reds_json with the `reds`, `skills` and `landed` verbs
//! (gather.rs). fleet-triage's pass reads them in process (triage/pass.rs); one store op is left
//! for a caller outside it:
//!
//! - `alerts-held --watches DIR --now T [--keep]`: the check(alert) row keys a triage pass may not close yet,
//!   a lone `*` for all of them (settle.rs); exits 1 when it cannot tell (alertmanager-fleet).

pub(super) mod gather;
mod hold;
pub(crate) mod live;
mod settle;

use super::io;
use crate::bench::routes;
use fleet_base::call::Call;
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

/// The op's exit code, or None for an op that is not `alerts-held`.
pub fn answer(c: &Call) -> Option<i32> {
    (c.op == "alerts-held").then(|| match held(c) {
        Ok(t) => {
            io::out(&t);
            0
        }
        Err(e) => {
            fleet_base::stream::err_line(&format!("fleet-bench: store: {e}"));
            1
        }
    })
}

/// The row keys `alerts-held` prints.
fn held(c: &Call) -> Result<String, String> {
    settle::alerts_held(
        fleet_base::call::need(c, "--watches")?,
        fleet_base::call::whole(c, "--now")?,
        c.flag("--keep").is_some(),
    )
}
