//! What agentctl reads outside its files: the runner's systemd units, the runners and stage holds
//! (agent-hold) and the singleton leases (fleet-lease). Each runs the program the bash ran, with the
//! same arguments, so its stubs and its fixtures read the same.

use super::Env;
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

/// The agent-hold resources that stop oneshot runner starts (.local/lib/runners-hold.sh): `runners`
/// for every machine, `runners.<host>` for this one.
pub(crate) fn holds() -> [String; 2] {
    [
        "runners".into(),
        format!("runners.{}", crate::hosts::short_name()),
    ]
}

/// The agent-hold that reads them: RUNNERS_HOLD_BIN, else the one beside this binary's checkout (as the
/// settings tool is), else the one on PATH when the binary cannot find its own path.
pub(crate) fn hold_bin() -> String {
    crate::env_set("RUNNERS_HOLD_BIN").unwrap_or_else(|| {
        fleet_base::checkout::local()
            .map(|l| l.join("bin/agent-hold").to_string_lossy().into_owned())
            .unwrap_or_else(|_| "agent-hold".into())
    })
}

/// The runners holds' state.
pub(crate) enum Hold {
    /// One is held: agent-hold's `held: ...` line, the resource that line names (for `kblab hold
    /// release`) and the runners hold checked (bash's RUNNERS_HELD, the status detail's `held: <name>`).
    Held {
        line: String,
        res: String,
        name: String,
    },
    Free,
    /// A check could not run (said on stderr when the caller asks).
    Failed,
}

/// Whether a runners hold stops oneshot starts. Only check's exit 1 is a hold, as in agentctl@.service,
/// so a broken agent-hold stops no start, and liveness reports it. `say` prints each failed check.
pub(crate) fn runners_held(say: bool) -> Hold {
    let bin = hold_bin();
    let mut failed = false;
    for r in holds() {
        let (rc, out) = fleet_base::code_and_out(
            Command::new(&bin)
                .args(["check", &r, "--no-caller"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        match rc {
            0 => {}
            1 => {
                let line = out.trim_end_matches('\n').to_string();
                let res = line
                    .strip_prefix("held: ")
                    .unwrap_or(&line)
                    .split_whitespace()
                    .next()
                    .unwrap_or(&r)
                    .to_string();
                return Hold::Held { line, res, name: r };
            }
            _ => {
                if say {
                    eprintln!("agent-hold check {r} failed (exit {rc})");
                }
                failed = true;
            }
        }
    }
    if failed {
        Hold::Failed
    } else {
        Hold::Free
    }
}

/// While the flow stage runner NAME's conf names (STAGE=) is held and the runner is not persistent, the
/// stage's `held: ...` line. A persistent runner passes: a start the unit skips is never retried, so it
/// reads its stage's hold itself. Read raw, as the unit's other checks read the conf.
pub(crate) fn stage_held(env: &Env, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(env.conf_path(name)).unwrap_or_default();
    let raw = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .unwrap_or("")
            .replace(['"', '\'', ' '], "")
    };
    let stage = raw("STAGE");
    if stage.is_empty() || raw("KIND") == "persistent" {
        return None;
    }
    crate::dispatch::verbs::stage_line(&hold_bin(), &stage, &["--no-caller"])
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
