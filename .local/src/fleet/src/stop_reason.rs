//! Why a unit was stopped or restarted, left for the unit's own stop hook (agent-web-exit): one line in
//! `<runtime dir>/unit-stop-reason/<unit>`, where a planner and the unit on one host always meet.

use std::path::PathBuf;

/// `unit`'s reason file, which its planner writes and its stop hook reads and removes.
pub(crate) fn file(unit: &str) -> PathBuf {
    fleet_base::runtime_dir()
        .join("unit-stop-reason")
        .join(unit)
}

/// Leave `reason` for `unit`'s stop hook. Never fails the stop.
pub(crate) fn note(unit: &str, reason: &str) {
    let f = file(unit);
    if f.parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
    {
        agent_core::files::report_write(&f, std::fs::write(&f, format!("{reason}\n")));
    }
}

/// Take back the reason [`note`] left, for a stop that never went out.
pub(crate) fn drop(unit: &str) {
    let _ = std::fs::remove_file(file(unit));
}
