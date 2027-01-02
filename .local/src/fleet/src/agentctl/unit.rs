//! What agentctl reads outside its files: the runner's systemd units and the singleton leases
//! (fleet-lease); the runners holds (agent-hold) are `crate::runners_hold`. Each runs the program the bash ran, with the
//! same arguments, so its stubs and its fixtures read the same.

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// `systemctl --user ARGS`, its stdout with the trailing newlines cut; empty when it fails to run.
fn systemctl(args: &[&str]) -> String {
    let (_, out) = fleet_base::code_and_out(
        Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    out.trim_end_matches('\n').to_string()
}

/// One property of a unit, as `systemctl show --value` prints it.
pub(crate) fn show(unit: &str, prop: &str) -> String {
    systemctl(&["show", unit, &format!("--property={prop}"), "--value"])
}

/// A timestamp property in epoch seconds, read as systemd's own `@<seconds>` (never its local-time
/// text); None when unset.
pub(crate) fn epoch(unit: &str, prop: &str) -> Option<i64> {
    let v = systemctl(&[
        "show",
        unit,
        &format!("--property={prop}"),
        "--value",
        "--timestamp=unix",
    ]);
    super::count(v.trim_start_matches('@')).filter(|t| *t != 0)
}

pub(crate) use crate::dispatch::jobs::runner_unit as service;

pub(crate) fn timer(name: &str) -> String {
    format!("agentctl-{name}.timer")
}

/// The runner service's ActiveState, SubState or Result.
pub(crate) fn of(name: &str, prop: &str) -> String {
    show(&service(name), prop)
}

/// The runner timer's next fire as a compact marker ("Fri 03:00:00"): fields 1 and 3 of its
/// `list-timers` row; empty when it has none.
pub(crate) fn next_run(name: &str) -> String {
    let t = timer(name);
    systemctl(&["list-timers", "--all"])
        .lines()
        .find(|l| l.contains(&t))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            format!(
                "{} {}",
                f.first().copied().unwrap_or(""),
                f.get(2).copied().unwrap_or("")
            )
        })
        .unwrap_or_default()
}

/// Epoch of a Persistent timer's first arming when it has never fired since; None otherwise. systemd
/// creates the stamp file when the timer is first armed and touches it on each fire, and after a restart
/// reads LastTriggerUSec back from it, so once the machine reboots a new runner's timer reads as fired
/// at its arming. A stamp still at its birth time is that seed; a filesystem with no birth time knows
/// no seed, so it reads as a fire.
pub(crate) fn timer_seed(timer: &str) -> Option<i64> {
    let data = crate::env_set("XDG_DATA_HOME").map_or_else(
        || agent_core::session::home().join(".local/share"),
        PathBuf::from,
    );
    let meta =
        std::fs::metadata(data.join("systemd/timers").join(format!("stamp-{timer}"))).ok()?;
    let secs = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
    };
    let born = secs(meta.created().ok()?)?;
    let modified = secs(meta.modified().ok()?)?;
    (born != 0 && (0..=1).contains(&(modified - born))).then_some(born)
}

/// `fleet-lease ARGS`: its exit (127 when it cannot run) and its output, stdout then stderr, as the bash
/// read `$(fleet-lease ... 2>&1)`.
pub(crate) fn lease(args: &[&str]) -> (i32, String) {
    match fleet_base::output(Command::new("fleet-lease").args(args).stdin(Stdio::null())) {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            (
                crate::rc_of(o.status),
                text.trim_end_matches('\n').to_string(),
            )
        }
        Err(_) => (127, String::new()),
    }
}

/// `fleet-lease held --lease L`'s exit: 0 this machine holds it, 1 another does, 2 none known.
pub(crate) fn lease_held(l: &str) -> (i32, String) {
    lease(&["held", "--lease", l])
}
