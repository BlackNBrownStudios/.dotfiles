//! Why a unit was stopped or restarted, left for the unit's own stop hook (agent-web-exit): one line in
//! `$UNIT_STOP_REASON_DIR/<unit>`, default `<runtime dir>/unit-stop-reason`, the file
//! `.local/lib/unit-stop-reason.sh` writes for its bash planners.

use std::path::PathBuf;

fn dir() -> PathBuf {
    crate::env_set("UNIT_STOP_REASON_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::runtime_dir().join("unit-stop-reason"))
}

/// Leave `reason` for `unit`'s stop hook. Never fails the stop.
pub(crate) fn note(unit: &str, reason: &str) {
    let dir = dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(unit), format!("{reason}\n"));
    }
}

/// Take back the reason [`note`] left, for a stop that never went out.
pub(crate) fn drop(unit: &str) {
    let _ = std::fs::remove_file(dir().join(unit));
}
