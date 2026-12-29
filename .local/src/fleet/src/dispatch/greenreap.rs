//! `green-reap --bin <fleet-dispatch>`: a kick's start of the reap that lands a PR that just turned
//! green (ar-11873). schedules-sync's green wake (prs.py, `dispatch_wake_green`) leaves the marker
//! `.green` in DIR, and the kick (pass.sh kick_start) asks this op once a kick.
//!
//! Why its own unit: the kick does not reap, and a green PR waited 15 to 30 minutes for the timed
//! pass. A transient unit outlives the kick's oneshot cgroup and never holds the kick's lock through
//! a reap. The marker is a file, not the `.wake` text, since that is overwritten by the next wake and
//! cut at 160 characters. A start that fails (a reap already runs in the unit, or no user manager)
//! keeps the marker, so the next kick tries again; the running reap may have read the PR before it
//! turned green.

use super::op::Ops;
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need};
use agent_core::store::dispatch_dir;

/// The transient unit the reap runs in; one at a time, since systemd refuses a second start.
const UNIT: &str = "fleet-dispatch-reap";

pub(crate) const OPS: &Ops = &[("green-reap", &["--bin"], 0, |c| {
    let bin = need(c, "--bin")?;
    if let Some(line) = green_reap(
        &dispatch_dir().join(".green"),
        |w| run(w, &Opt::silent()).ok(),
        bin,
    ) {
        emit(format!("{line}\n"));
    }
    Ok(0)
})];

/// With the marker there, start `<bin> reap` in UNIT and say what came of it; None with no marker.
/// The marker goes before the start, so a green that lands while the start runs leaves a new one.
fn green_reap(
    marker: &std::path::Path,
    start: impl Fn(&[&str]) -> bool,
    bin: &str,
) -> Option<String> {
    std::fs::remove_file(marker).ok()?;
    let path = format!(
        "--setenv=PATH={}",
        std::env::var("PATH").unwrap_or_default()
    );
    let unit = format!("--unit={UNIT}");
    let words = [
        "systemd-run",
        "--user",
        &unit,
        "--collect",
        "--quiet",
        "--property=WorkingDirectory=/",
        &path,
        "--",
        bin,
        "reap",
    ];
    Some(if start(&words) {
        format!("kick: a PR turned green, reap started in unit {UNIT} to land it")
    } else {
        let _ = std::fs::write(marker, "");
        format!("kick: a PR turned green, but no reap started (unit {UNIT} runs already, or no user manager): the next kick tries again")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_marker_starts_a_reap_and_goes_a_failed_start_keeps_it_and_no_marker_starts_none() {
        let d = std::env::temp_dir().join(format!("green-reap-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let m = d.join(".green");
        let calls = RefCell::new(Vec::<String>::new());
        let start = |ok: bool| {
            let calls = &calls;
            move |w: &[&str]| {
                calls.borrow_mut().push(w.join(" "));
                ok
            }
        };
        std::fs::write(&m, "").unwrap();
        let said = green_reap(&m, start(true), "/b/fleet-dispatch").unwrap();
        assert!(
            said.contains("reap started in unit fleet-dispatch-reap"),
            "{said}"
        );
        assert!(calls.borrow()[0].contains("--unit=fleet-dispatch-reap "));
        assert!(calls.borrow()[0].ends_with("-- /b/fleet-dispatch reap"));
        assert!(!m.exists());
        std::fs::write(&m, "").unwrap();
        let said = green_reap(&m, start(false), "/b/fleet-dispatch").unwrap();
        assert!(
            said.contains("no reap started (unit fleet-dispatch-reap runs already"),
            "{said}"
        );
        assert!(m.exists());
        // NEGATIVE CONTROL: no marker, no start
        std::fs::remove_file(&m).unwrap();
        calls.borrow_mut().clear();
        assert_eq!(green_reap(&m, start(true), "/b/fleet-dispatch"), None);
        assert!(calls.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
