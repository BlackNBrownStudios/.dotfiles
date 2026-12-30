//! fleet-assess: is this machine overloaded, by whom, and can each consumer hear a message (`usage.txt`)?
//! The verdict is the load gate fleet-dispatch (`dispatch/load.rs` assess_why) and the fleet-thermal
//! watch act on; the report around it names who to stop and how. Load is the primary signal. Tctl up to
//! the boost ceiling is not: a Zen 4 part boosts until it reads 95 C, so 90s under one busy thread is by
//! design. Past it, at FLEET_CRIT_TCTL, Tctl alone holds. The Tctl reader and its two marks are
//! `.local/lib/cpu-temp.sh`'s, ported in [`tctl`].

mod fleet;
mod gate;
mod gh;
mod rows;
#[cfg(test)]
mod tests;
mod textfile;

use crate::out_line;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const ASSESS_USAGE: &str = include_str!("usage.txt");

/// The marks an env var may move, with their defaults (each a `: "${NAME:=v}"` line of the bash).
const MARK_DEFAULTS: [(&str, &str); 7] = [
    ("FLEET_HOLD_LOAD_X", "1.75"), // 1-min load / cores at or above this -> HOLD (CPU ~0% idle by here)
    ("FLEET_CLEAR_LOAD_X", "1"),   // below this (and memory below) -> CLEAR
    ("FLEET_HOLD_MEM_PCT", "10"),  // MemAvailable % below this -> HOLD
    ("FLEET_CLEAR_MEM_PCT", "25"), // at or above this -> may CLEAR
    ("FLEET_HOLD_STALL_PCT", "20"), // memory stall (PSI some avg10) at or above this -> HOLD: swapping hard while
    // MemAvailable still reads fine (2026-11-06: 48% free, 63G in zram, kswapd0 at 95% CPU).
    // Provisional: revisit if fleet-thermal pages on a stall HOLD with no swap-in activity.
    ("FLEET_CLEAR_STALL_PCT", "5"), // stall under this -> may CLEAR
    ("FLEET_EXTREME_LOAD_X", "3"), // 5-min load / cores at or above this on a HOLD -> the thermal probe pages
                                   // urgent: the human asked to hear of extreme load (2026-11-19, ar-3424); 2026-10-23 sat at 4x.
];
/// With Tctl at FLEET_HOT_TCTL, load at least this many times the cores holds.
const HOT_LOAD_X: f64 = 1.5; // mechanism: the throttle point under load, cpu-temp.sh's FLEET_HOT_TCTL

/// The verdict's marks, each kept as written: a reason prints it as given.
#[derive(Clone)]
pub(crate) struct Marks {
    pub hold_x: String,
    pub clear_x: String,
    pub hold_mem: String,
    pub clear_mem: String,
    pub hold_stall: String,
    pub clear_stall: String,
    pub extreme: String,
    pub hot: String,
    pub crit: String,
}

impl Marks {
    /// The env's marks over the defaults; `hot` and `crit` are cpu-temp.sh's, as `tctl` read them.
    fn from_env(hot: &str, crit: &str) -> Marks {
        let m = |k: &str| {
            let d = MARK_DEFAULTS
                .iter()
                .find(|(n, _)| *n == k)
                .map_or("", |(_, v)| *v);
            crate::var_or(k, d)
        };
        Marks {
            hold_x: m("FLEET_HOLD_LOAD_X"),
            clear_x: m("FLEET_CLEAR_LOAD_X"),
            hold_mem: m("FLEET_HOLD_MEM_PCT"),
            clear_mem: m("FLEET_CLEAR_MEM_PCT"),
            hold_stall: m("FLEET_HOLD_STALL_PCT"),
            clear_stall: m("FLEET_CLEAR_STALL_PCT"),
            extreme: m("FLEET_EXTREME_LOAD_X"),
            hot: hot.into(),
            crit: crit.into(),
        }
    }
}

/// A number as awk reads a string: 0 when it is none.
pub(crate) use agent_core::machine_mode::num;

/// The decision, in priority order: "VERDICT reason" for 1-min load `l` on `c` cores, Tctl `t` ("-"
/// unread), `m`% memory free, a load hold set (`held`) and `s`% memory stall.
pub(crate) fn verdict(l: &str, c: f64, t: &str, m: f64, held: bool, s: &str, k: &Marks) -> String {
    let x = if c > 0.0 { num(l) / c } else { 0.0 };
    let tv = (t != "-").then(|| num(t));
    let sv = num(s);
    let (hm, cm, cs) = (num(&k.hold_mem), num(&k.clear_mem), num(&k.clear_stall));
    let warm = tv.is_some_and(|v| v >= num(&k.hot));
    // fleet-dispatch (dispatch/load.rs assess_why) matches "HOLD tctl ... critical" to name the temperature in its hold: keep the wording.
    if tv.is_some_and(|v| v >= num(&k.crit)) {
        return format!("HOLD tctl {t} C >= {} C critical", k.crit);
    }
    if x >= num(&k.hold_x) {
        return format!("HOLD load {x:.1}x cores >= {}x", k.hold_x);
    }
    if m < hm {
        return format!("HOLD memory {}% free < {}%", m as i64, hm as i64);
    }
    if sv >= num(&k.hold_stall) {
        return format!("HOLD memory stall {sv:.1}% >= {}% (swapping)", k.hold_stall);
    }
    if warm && x >= HOT_LOAD_X {
        return format!("HOLD tctl {t} C at {x:.1}x cores");
    }
    // A held machine clears only back under the throttle point, so a host hovering at the critical
    // mark does not trip and clear on every sample.
    let low = x < num(&k.clear_x) && m >= cm && sv < cs && !warm;
    match () {
        _ if held && warm => format!("HOLD held, tctl {t} C not yet under {} C", k.hot),
        _ if held && low => format!(
            "CLEAR load {x:.1}x < {}x, memory {}% free, stall {sv:.1}%",
            k.clear_x, m as i64
        ),
        _ if held && sv >= cs => format!(
            "HOLD held, memory stall {sv:.1}% not yet under {}%",
            k.clear_stall
        ),
        _ if held => format!("HOLD held, load {x:.1}x not yet under {}x", k.clear_x),
        _ => format!("OK load {x:.1}x cores"),
    }
}

/// The `page:` lines of a fleet-thermal trip (SENTINEL.md, "A trip's level"): urgent with a `reason:`
/// at FLEET_CRIT_TCTL (near thermal shutdown, at any load) or at FLEET_EXTREME_LOAD_X of 5-min load
/// `l5`, else low, which brings a trip that was urgent back to the watch's own level.
pub(crate) fn thermal_page(l5: &str, c: f64, t: &str, k: &Marks, host: &str) -> String {
    let x = if c > 0.0 { num(l5) / c } else { 0.0 };
    if t != "-" && num(t) >= num(&k.crit) {
        let crit = &k.crit;
        format!("page: urgent\nreason: {host} CPU at {t} C, at or over the {crit} C critical mark (near its thermal shutdown)")
    } else if x >= num(&k.extreme) {
        format!(
            "page: urgent\nreason: 5-min load {x:.1}x cores, past the {}x extreme mark",
            k.extreme
        )
    } else {
        "page: low".into()
    }
}

/// A command's stdout with its trailing newlines cut, as `$(...)` reads it; None when it fails.
pub(crate) fn run_out(prog: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(prog);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    let o = crate::output(&mut c).ok()?;
    let text = String::from_utf8_lossy(&o.stdout)
        .trim_end_matches('\n')
        .to_string();
    o.status.success().then_some(text)
}

/// `<checkout>/.local/<rel>`, the copy beside this binary, else `rel`'s file name for PATH.
fn beside(rel: &str) -> String {
    match crate::front::local() {
        Ok(l) => l.join(rel).display().to_string(),
        Err(_) => rel.rsplit('/').next().unwrap_or(rel).into(),
    }
}

/// cpu-temp.sh's FLEET_HOT_TCTL and FLEET_CRIT_TCTL (the env wins, as the lib sets them) and its
/// `read_tctl`, ported: the boot-cause and dispatch-probe copies stay bash, and `tctl_marks_are_cpu_temps`
/// holds the marks to the lib's.
pub(crate) fn tctl() -> (String, String, String) {
    let t = read_tctl(
        &crate::var_or("CPU_TEMP_HWMON", "/sys/class/hwmon"),
        &crate::var_or("CPU_TEMP_THERMAL", "/sys/class/thermal"),
    );
    (
        crate::var_or("FLEET_HOT_TCTL", HOT_TCTL),
        crate::var_or("FLEET_CRIT_TCTL", CRIT_TCTL),
        t,
    )
}
pub(super) const HOT_TCTL: &str = "95"; // mechanism: cpu-temp.sh's throttle point, this Zen part boosts to 95 C
pub(super) const CRIT_TCTL: &str = "100"; // mechanism: cpu-temp.sh's critical mark, past the boost ceiling

/// Tctl from the k10temp hwmon (AMD), else the hottest positive thermal zone, else "-", in C to one
/// decimal, under the hwmon and thermal roots given.
pub(super) fn read_tctl(hwmon: &str, thermal: &str) -> String {
    let sorted = |root: &str, prefix: &str| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(prefix))
            })
            .collect();
        v.sort();
        v
    };
    let milli =
        |p: std::path::PathBuf| crate::read_text(p).and_then(|t| t.trim_end().parse::<u64>().ok());
    let c = |v: u64| format!("{:.1}", v as f64 / 1000.0);
    for h in sorted(hwmon, "hwmon") {
        if crate::read_text(h.join("name")).is_some_and(|n| n.trim_end() == "k10temp") {
            if let Some(v) = milli(h.join("temp1_input")) {
                return c(v);
            }
        }
    }
    let zones = sorted(thermal, "thermal_zone");
    zones
        .into_iter()
        .filter_map(|z| milli(z.join("temp")))
        .filter(|v| *v > 0)
        .max()
        .map_or("-".into(), c)
}

/// Field `i` (0-based, split on single blanks as `cut -d' '`) of a file's first line, else "0".
fn load_field(i: usize) -> String {
    let path = crate::var_or("FLEET_LOADAVG", "/proc/loadavg");
    match crate::read_text(path) {
        Some(t) => t
            .lines()
            .next()
            .unwrap_or("")
            .split(' ')
            .nth(i)
            .unwrap_or("")
            .into(),
        None => "0".into(),
    }
}

/// A `/proc/meminfo` field in kB, 0 when absent.
fn meminfo(text: &str, key: &str) -> f64 {
    let line = text.lines().find_map(|l| l.strip_prefix(key));
    line.and_then(|l| l.split_whitespace().next())
        .map_or(0.0, num)
}

/// MemAvailable as a whole percent of MemTotal; 100 when unreadable.
pub(crate) fn mem_pct(text: &str) -> i64 {
    let t = meminfo(text, "MemTotal:");
    if t > 0.0 {
        (meminfo(text, "MemAvailable:") * 100.0 / t) as i64
    } else {
        100
    }
}

/// Percent of the last 10 s that some task stalled on memory (PSI `some` avg10); "0" when the
/// kernel has no PSI.
pub(crate) fn mem_stall(psi: Option<&str>) -> String {
    let some = psi.and_then(|t| t.lines().find(|l| l.starts_with("some ")));
    let avg = some.and_then(|l| l.split_whitespace().find_map(|f| f.strip_prefix("avg10=")));
    avg.unwrap_or("0").into()
}

/// Swap in use, in GiB (zram here): shown beside the stall, not gated on, since cold pages sit there harmlessly.
fn swap_used_gb(text: &str) -> String {
    format!(
        "{:.1}",
        (meminfo(text, "SwapTotal:") - meminfo(text, "SwapFree:")) / 1048576.0
    )
}

/// `agent-hold`, the copy beside this binary: the kind of a hold is its to say.
fn hold_list(kind_load: bool) -> String {
    let tool = beside("bin/agent-hold");
    let args: &[&str] = if kind_load {
        &["list", "--kind", "load"]
    } else {
        &["list"]
    };
    run_out(&tool, args).unwrap_or_default()
}

/// The fleet-thermal watch's own state file: TRIP while it is tripped.
fn watch_trip_file() -> PathBuf {
    agent_core::paths::home_state_dir("SENTINEL_STATE", "watch-companion")
        .join("fleet-thermal.state")
}

/// The probes and the bare report: the verdict and what is behind it.
fn assess(flag: &str) -> i32 {
    let (load, cores) = (
        load_field(0),
        std::thread::available_parallelism().map_or(1, |n| n.get()),
    );
    let (hot, crit, tctl) = tctl();
    let marks = Marks::from_env(&hot, &crit);
    let mi = crate::read_text("/proc/meminfo").unwrap_or_default();
    let mem = mem_pct(&mi);
    let psi = crate::read_text(crate::var_or("FLEET_PSI_MEM", "/proc/pressure/memory"));
    let stall = mem_stall(psi.as_deref());
    // A load hold (unity, cpu: agent-hold's kind load) keeps the verdict at HOLD until CLEAR. A resource
    // hold or a desktop claim says nothing about this machine's load: it would drop the trip line from
    // 1.75x to 1x (fleet-thermal paged high 36 times in 8 hours on one dispatch hold).
    let mut held = !hold_list(true).is_empty();
    // The watch's own trip counts as a hold, so it clears at the low mark (about 31 trips and 63 pages in
    // the 7 days to 2026-11-06 without). Only the watch: fleet-dispatch's gate keeps the high mark.
    let trip = crate::read_text(watch_trip_file());
    held |= flag == "--thermal-probe" && trip.is_some_and(|t| t.trim_end_matches('\n') == "TRIP");
    let c = cores as f64;
    let v = verdict(&load, c, &tctl, mem as f64, held, &stall, &marks);
    if flag == "--watch-probe" || flag == "--thermal-probe" {
        out_line(&format!(
            "{v} (load {load}/{cores}, tctl {tctl} C, mem {mem}% free, stall {stall}%)"
        ));
        if !v.starts_with("HOLD") {
            return 0;
        }
        if flag == "--thermal-probe" {
            out_line(&thermal_page(
                &load_field(1),
                c,
                &tctl,
                &marks,
                &crate::hosts::this_host(),
            ));
        }
        return 1;
    }
    let blocked_now = rows::d_threads(&rows::d_sample());
    out_line(&format!("headroom: load {load} / {cores} cores, tctl {tctl} C, memory {mem}% free (stall {stall}%, swap {}G used), {blocked_now} threads blocked on I/O", swap_used_gb(&mi)));
    out_line(&gh::budget());
    gate::Gate::from_env()
        .line()
        .iter()
        .for_each(|l| out_line(l));
    holds(held);
    out_line(&format!("verdict: {v}\n"));
    tables();
    0
}

/// The report's holds: each with its age and who set it, or none.
fn holds(held: bool) {
    if !held {
        return out_line("holds: none");
    }
    out_line("holds:");
    for l in hold_list(false).lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        out_line(&format!("  {} since {} by {}: {}", g(0), g(1), g(2), g(3)));
    }
}

/// The report's tables: the heavy rows, then the threads blocked on I/O when there are any.
fn tables() {
    let row = [
        "PID", "CPU", "NI", "CLASS", "SESSION", "WORKTREE", "COMM", "PANE", "TREE",
    ]
    .map(String::from);
    out_line(&rows::row_line(&row));
    rows::rows().iter().for_each(|r| out_line(r));
    let blocked = rows::blocked_rows();
    if blocked.is_empty() {
        return;
    }
    out_line("\nblocked on I/O (0% CPU, each thread counts 1 toward load):");
    let head = [
        "PID", "THR", "AGE", "COMM", "CLASS", "SESSION", "WORKTREE", "WCHAN", "OPEN",
    ];
    out_line(&rows::blocked_line(&head));
    blocked
        .iter()
        .for_each(|b| out_line(&rows::blocked_line(&b.split('\t').collect::<Vec<_>>())));
}

pub fn cli(args: &[String]) -> i32 {
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    match arg(0) {
        "-h" | "--help" => {
            print!("{ASSESS_USAGE}");
            0
        }
        "--textfile" => textfile::main(arg(1)),
        "--blocked" => {
            rows::blocked_rows().iter().for_each(|l| out_line(l));
            0
        }
        "--github" => {
            out_line(&gh::budget());
            0
        }
        "--gh-callers" => {
            let since = if arg(1).is_empty() { "0" } else { arg(1) };
            let Some(since) = crate::count(since) else {
                eprintln!(
                    "fleet-assess --gh-callers: SINCE_EPOCH must be digits, got '{}'",
                    arg(1)
                );
                return 2;
            };
            print!("{}", gh::callers_report(&gh::calls_dir(), since));
            0
        }
        "--fleet" => fleet::main(),
        "--gate" => {
            gate::Gate::from_env()
                .line()
                .iter()
                .for_each(|l| out_line(l));
            0
        }
        flag => assess(flag),
    }
}
