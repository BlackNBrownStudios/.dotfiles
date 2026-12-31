//! `--textfile [DIR]`: this machine's Unity gate, Tctl, run units and run ledger as node_exporter
//! textfile gauges (fleet_local.prom), the gate row on the hub board and in Grafana.

use super::gate::{base_name, branch_of, repo_of, Gate, Run, LEDGER_WINDOW_SECS};
use super::{rows, run_out};
use std::collections::BTreeMap;
use std::path::Path;

/// headroom.json older than this (min) publishes no run units: a missing reading is never 0 units.
const RUN_UNITS_FRESH_MIN: u64 = 45; // mechanism: three dispatch passes missed

/// A label value: `\` and `"` escaped, a newline read as a space.
fn label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}

/// One fleet_local_gate line per session, worktree, branch, platform and repo, sorted: two runs with
/// the same labels (two PlayMode runs in one worktree) collapse to the older.
pub(crate) fn gate_lines(runs: &[Run], session: impl Fn(&str) -> String) -> Vec<String> {
    let mut m: BTreeMap<String, (f64, String)> = BTreeMap::new();
    for r in runs {
        let k = format!(
            "fleet_local_gate{{session=\"{}\",worktree=\"{}\",branch=\"{}\",platform=\"{}\",repo=\"{}\"}}",
            label(&session(&r.pid)), label(base_name(&r.proj)), label(&branch_of(&r.proj)), label(&r.what), label(&repo_of(&r.proj))
        );
        let v = super::num(&r.secs);
        if m.get(&k).is_none_or(|(old, _)| v > *old) {
            m.insert(k, (v, r.secs.clone()));
        }
    }
    m.into_iter()
        .map(|(k, (_, s))| format!("{k} {s}"))
        .collect()
}

/// claude processes whose parent is not claude: one per session, this machine's.
fn agent_count() -> usize {
    let pids = run_out("pgrep", &["-x", "claude"]).unwrap_or_default();
    let proc = Path::new("/proc");
    let parent_comm = |p: &str| {
        crate::procs::ppid_of(proc, p).and_then(|q| crate::read_text(proc.join(q).join("comm")))
    };
    pids.lines()
        .filter(|p| parent_comm(p).is_none_or(|c| c.trim_end() != "claude"))
        .count()
}

/// `(units, max)`: the run units this machine's agent sessions hold, out of its size. A fleet worker
/// places only light runs, so its units are its live session count and its size the one the lease
/// holder's last pass measured for it (headroom.json `hosts`), none when that is stale. The lease
/// holder's units and size are that pass's `live_runs` and `units_max`. None, so no series, on a
/// machine that is neither, or when the file is stale or lacks the two numbers.
pub(crate) fn run_units(
    sessions: usize,
    hr: &Path,
    holder: bool,
    host: &str,
    on_roster: bool,
) -> Option<(String, Option<String>)> {
    let fresh = crate::mtime(hr)
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|a| a.as_secs() < RUN_UNITS_FRESH_MIN * 60);
    let doc = fresh
        .then(|| crate::read_text(hr).and_then(|t| fleet_base::json::parse(&t)))
        .flatten();
    let number = |v: &fleet_base::json::Value| (v.kind() == "number").then(|| v.text());
    if !holder && on_roster {
        let max = doc.as_ref().and_then(|d| number(d.at("hosts").at(host)));
        return Some((sessions.to_string(), max));
    }
    let d = doc?;
    Some((number(d.at("live_runs"))?, Some(number(d.at("units_max"))?)))
}

/// A gauge's HELP and TYPE lines.
fn head(out: &mut String, name: &str, help: &str) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
}

/// What the file says, gathered: the gate lines, Tctl and its critical mark, the run units, the
/// ledger's day by result and its by-hour and failed lines.
pub(crate) struct Facts {
    pub gates: Vec<String>,
    pub tctl: String,
    pub crit: String,
    pub units: Option<(String, Option<String>)>,
    pub finished: Vec<(String, usize)>,
    pub hours: (Vec<String>, Vec<String>),
}

/// The file's text.
pub(crate) fn body(f: &Facts) -> String {
    let mut o = String::new();
    head(
        &mut o,
        "fleet_local_gate",
        "Headless Unity run on this machine; value is seconds since it started.",
    );
    f.gates.iter().for_each(|l| o.push_str(&format!("{l}\n")));
    // no series when the host has no sensor, never a 0
    if f.tctl != "-" {
        let help = format!("CPU temperature as fleet-assess reads it (k10temp Tctl, else the hottest thermal zone); holds at {} C.", f.crit);
        head(&mut o, "fleet_cpu_tctl_celsius", &help);
        o.push_str(&format!("fleet_cpu_tctl_celsius {}\n", f.tctl));
    }
    if let Some((units, max)) = &f.units {
        head(&mut o, "fleet_run_units", "Run units the agent sessions here hold (heavy 2, light 1); a worker: its live sessions, the dispatching machine: as of the last pass.");
        o.push_str(&format!("fleet_run_units {units}\n"));
        if let Some(max) = max {
            head(&mut o, "fleet_run_units_max", "Run units this machine takes as the lease holder's last pass measured it: its sessions plus the ones its memory and pace hold.");
            o.push_str(&format!("fleet_run_units_max {max}\n"));
        }
    }
    head(
        &mut o,
        "fleet_local_gate_finished",
        "Local Unity runs that ended in the last 24h, by result (playground run ledger).",
    );
    f.finished.iter().for_each(|(r, n)| {
        o.push_str(&format!(
            "fleet_local_gate_finished{{result=\"{r}\"}} {n}\n"
        ))
    });
    head(
        &mut o,
        "fleet_local_gate_by_hour",
        "Those runs by the hour they ended; hour = its start, epoch seconds.",
    );
    f.hours.0.iter().for_each(|l| o.push_str(&format!("{l}\n")));
    head(
        &mut o,
        "fleet_local_gate_failed",
        "Those runs that did not pass, by the hour they ended and branch.",
    );
    f.hours.1.iter().for_each(|l| o.push_str(&format!("{l}\n")));
    o
}

/// Write `text` to DIR/fleet_local.prom through a temp file renamed over it, so a scrape never reads half.
pub(crate) fn write(dir: &Path, text: &str) -> i32 {
    use std::os::unix::fs::PermissionsExt;
    if !dir.is_dir() {
        eprintln!("fleet-assess: {} is not a directory", dir.display());
        return 1;
    }
    let tmp = dir.join(format!(".fleet_local.prom.{}", std::process::id()));
    let done = std::fs::write(&tmp, text)
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)))
        .and_then(|()| std::fs::rename(&tmp, dir.join("fleet_local.prom")));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return 1;
    }
    0
}

/// `--textfile [DIR]`: DIR, else the collector's directory; nothing on a machine with none.
pub(crate) fn main(dir: &str) -> i32 {
    let dir = if dir.is_empty() {
        fleet_base::promtext::textfile_dir()
    } else {
        Some(dir.to_string())
    };
    let Some(dir) = dir else { return 0 };
    let gate = Gate::from_env();
    let gates = gate_lines(&super::gate::runs(), |pid| {
        rows::session_of(rows::pid_tmux(pid).as_ref())
    });
    let (_, crit, tctl) = super::tctl();
    let host = crate::hosts::this_host();
    let on_roster = crate::hosts::roster()
        .iter()
        .any(|h| h.at("name").text() == host);
    let hr = agent_core::store::dispatch_dir().join("headroom.json");
    let units = run_units(
        agent_count(),
        &hr,
        crate::hosts::lease_held(),
        &host,
        on_roster,
    );
    let facts = Facts {
        gates,
        tctl,
        crit,
        units,
        finished: gate.stats(LEDGER_WINDOW_SECS),
        hours: gate.hours(),
    };
    write(Path::new(&dir), &body(&facts))
}
