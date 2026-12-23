//! What `run`, `langfuse` and the pushes read and write, and the time they run at.

use super::due::When;
use crate::dispatch::sys::var;
use crate::outcome_rows::DAY;
use crate::outcomes;
use fleet_base::call::{emit, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// The revert window every stored row was read with; another makes rows incomparable.
const FINAL_DAYS: i64 = 7; // mechanism: what `final` means on a row, not a knob; SO_FINAL_DAYS is for tests
/// How long after a merge a fix that names it still counts (session-outcomes.sh has the same default
/// for `rework` and fleet-bench).
const VERIFY_DAYS: i64 = 30; // mechanism: what `verified` means on a row; SO_REWORK_VERIFY_DAYS is for tests

/// `SO_OUT`, `SO_SESSIONS`, `SO_NOW` and `SO_PROJECT_MAP` name others.
pub(super) struct Env {
    pub sessions: PathBuf,
    pub out: PathBuf,
    pub map: PathBuf,
    pub now: i64,
    pub final_days: i64,
    pub verify_days: i64,
}

impl Env {
    pub fn load() -> Result<Env, String> {
        let days = |name: &str, default: i64| match var(name) {
            Some(v) => v
                .parse()
                .map_err(|_| format!("{name}='{v}' is not a whole number")),
            None => Ok(default),
        };
        Ok(Env {
            sessions: agent_core::store::env_dir("SO_SESSIONS", "sessions"),
            out: out_dir()?,
            map: var("SO_PROJECT_MAP").map_or_else(
                || agent_core::session::home().join(".config/shared-hooks/project-map.json"),
                PathBuf::from,
            ),
            now: days("SO_NOW", clock::now())?,
            final_days: days("SO_FINAL_DAYS", FINAL_DAYS)?,
            verify_days: days("SO_REWORK_VERIFY_DAYS", VERIFY_DAYS)?,
        })
    }

    pub fn when(&self) -> When {
        When {
            now: self.now as f64,
            days: self.final_days as f64,
            verify_days: self.verify_days as f64,
        }
    }

    /// The UTC day the observation band opens: a queue read reaches every item active since then.
    pub fn band_day(&self) -> String {
        day(self.now - self.final_days * DAY)
    }

    /// The newest outcome row of every session, in session order; none before the first run.
    pub fn newest(&self) -> Result<Vec<Value>, String> {
        let rows = outcomes::newest(&outcomes::files(&self.out)?, None)?;
        Ok(rows.values().filter_map(|t| json::parse(t)).collect())
    }
}

/// The UTC day of an epoch.
pub(super) fn day(t: i64) -> String {
    json::head(&clock::utc_z(t), 10).to_string()
}

/// The outcomes store to write: this crate is its one registered writer.
fn out_dir() -> Result<PathBuf, String> {
    match agent_core::paths::env_path("SO_OUT") {
        Some(d) => Ok(d),
        None => agent_core::store_write_dir!("outcomes").map_err(|e| e.to_string()),
    }
}

/// `out-dir`: the store the bash verbs write (`lessons` its cache, `backfill-harness` its months).
pub fn out_op(_: &Call) -> Result<i32, String> {
    emit(out_dir()?.display().to_string());
    Ok(0)
}

/// `text` written to `file`, its directory made first.
pub(super) fn put(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, text)
}
