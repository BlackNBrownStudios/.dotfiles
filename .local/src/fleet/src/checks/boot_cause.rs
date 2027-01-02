//! boot-cause - every boot leaves a recorded cause for how the boot before it ended.
//!
//!   boot-cause sample          write the power and load sample the next boot reads (boot-cause-sample.timer)
//!   boot-cause record          classify how the previous boot ended, append it to the record (boot-cause-record.service)
//!   boot-cause last [--json]   the newest record: cause, evidence, the last log, what could not be checked
//!   boot-cause tctl            the CPU temperature now, in C to one decimal, or - with no sensor (fleet-assess's read_tctl)
//!
//! A hard power loss leaves nothing on the dead host: the journal just stops. So the cause is built
//! from what survives, in this order: a pstore dump or a kernel fault in the last kernel log, the last
//! power sample (AC, battery, UPS) the minute timer saved before the log stopped, and a house power
//! event seen from outside (other hosts whose node_boot_time_seconds is in the same window, from
//! Prometheus), then a last sample at the CPU throttle point (`thermal-suspect`). A death with none of
//! those is still recorded, as `silent-death` with the journal's last line and `gaps` naming what could
//! not be checked, never as an unknown. Each sample also carries the CPU temperature and the kernel, so
//! a record names the kernel it died on and how many boots on that kernel ended unclean.
//!
//! Files: $BOOT_CAUSE_DIR/<host>.jsonl (the record, one line per boot), $BOOT_CAUSE_STATE/samples.log
//! (the last SAMPLE_KEEP samples). Why and the reading guide: docs/operations/boot-cause.md.
//! Settings: BOOT_CAUSE_HOST, _DIR, _STATE, _PSTORE, _POWER, _THERMAL, _HWMON, _BOOT_ID, _BOOT_EPOCH
//! (tests point each at a fixture), FLEET_HOT_TCTL, and CC_PROM_URL as `agent-core prom` reads it.

use std::cmp::Ordering;
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};

const USAGE: &str = "boot-cause - every boot leaves a recorded cause for how the boot before it ended.

  boot-cause sample          write the power and load sample the next boot reads (boot-cause-sample.timer)
  boot-cause record          classify how the previous boot ended, append it to the record (boot-cause-record.service)
  boot-cause last [--json]   the newest record: cause, evidence, the last log, what could not be checked
  boot-cause tctl            the CPU temperature now, in C to one decimal, or - with no sensor (fleet-assess's read_tctl)
";

/// The usage exit, as the bash had it.
const EX_USAGE: i32 = 2; // mechanism: the exit contract the bash gave a bad verb and a store it could not resolve

// The last samples kept. One a minute is the one timer cadence (boot-cause-sample.timer): no event
// says "the power is about to go", so the sample before death is the only record of the state it died in.
const SAMPLE_KEEP: usize = 10; // mechanism: ten minutes of the one-a-minute timer
                               // Other hosts booting inside +-CO_WINDOW seconds of this boot, at CO_MIN or more: one cause for all of them.
const CO_WINDOW: i64 = 600; // mechanism: a house power event brings hosts back within minutes of each other
const CO_MIN: usize = 3; // mechanism: two hosts rebooting together is still a coincidence
                         // Lines of the previous boot's log the record reads, the last SHUT_LINES of which decide whether it
                         // shut down (a shutdown's target lines sit within the last 10), and the ones the record keeps.
const TAIL_LINES: &str = "60"; // mechanism: covers the shutdown lines plus the record's own keep
const SHUT_LINES: usize = 20; // mechanism: twice the 10 lines a shutdown's targets sit in
const KEEP_LINES: usize = 15; // mechanism: enough of the end to read what it was doing
                              // A UPS query that hangs must not cost the whole sample (the unit's TimeoutStartSec is 20).
const UPS_TIMEOUT: &str = "5"; // mechanism: under the unit's 20 s start timeout
                               // Kernel lines before the end that count as the cause: an OOM kill hours earlier is not why it died.
const KERN_LINES: &str = "40"; // mechanism: the kernel's last minutes on a busy box
                               // A sample older than this before the log stopped says nothing about the death (the timer had stopped).
const SAMPLE_FRESH: f64 = 300.0; // mechanism: five missed ticks of the one-a-minute timer
                                 // A pstore dump this long before the log stopped is still this death's.
const PSTORE_SLACK: i64 = 300; // mechanism: the journal can stop flushing minutes before the panic
                               // A last sample on battery at or under this percent is battery-exhausted.
const BATTERY_LOW: i64 = 5; // mechanism: where laptops cut power on their own

/// FLEET_HOT_TCTL's default, embedded by build.rs from cpu-temp.sh, its one home (fleet-assess holds at it in bash).
const HOT_DEFAULT: &str = env!("FLEET_HOT_TCTL");

/// A shutdown the system finished ends its log on these; a boot that merely contained a journald
/// restart has "Journal stopped" far from the end, which is why only the last lines count.
const REBOOT_RE: &str = r"Reached target (System )?Reboot|Rebooting\.";
const HALT_RE: &str =
    r"Reached target (System )?(Power[- ]?Off|Halt)|Powering off|Journal stopped|Shutting down\.";
/// A kernel line that names why it died, matched case folded as `grep -iE`.
const FAULT_RE: &str = r"Kernel panic|BUG:|Oops:|Hardware Error|mce: \[Hardware|NVRM: Xid|amdgpu.*(ring .* timeout|GPU reset)|Out of memory|Killed process|critical temperature|thermal.*shut";

const GAP_NO_JOURNAL: &str = "the journal holds no previous boot: persistent journal missing or rotated (etc/systemd/journald.conf.d/50-journal-size.conf)";
const GAP_NO_PROM: &str = "Prometheus did not answer (CC_PROM_URL in ~/.config/command-center/env): could not check whether other hosts rebooted together, a house power event";
const GAP_NO_SAMPLE: &str = "no power sample from the previous boot: boot-cause-sample.timer was not running, so AC, battery and UPS at death are unknown";
const GAP_NO_UPS: &str =
    "no UPS reachable from this host (no NUT or apcupsd): UPS state at death is unknown";
const SILENT: &str = "no panic, no pstore dump, no kernel fault, no low battery or UPS alarm, no other host rebooting with it: a freeze, a hard reset or a power cut that took only this host";

/// Where every file and setting is, read once as the bash's top did.
struct Cfg {
    host: String,
    dir: String,
    state: PathBuf,
    pstore: PathBuf,
    power: PathBuf,
    thermal: PathBuf,
    hwmon: PathBuf,
    boot_id: String,
}

impl Cfg {
    fn from_env() -> Result<Cfg, String> {
        let host =
            fleet_base::env_set("BOOT_CAUSE_HOST").unwrap_or_else(fleet_store::hosts::host_name);
        let dir = match fleet_base::env_set("BOOT_CAUSE_DIR") {
            Some(d) => d,
            None => agent_core::store_write_dir!("boots")
                .map_err(|e| format!("store_dir: {e:#}"))?
                .display()
                .to_string(),
        };
        let state = fleet_base::env_set("BOOT_CAUSE_STATE").map_or_else(
            || {
                let base = fleet_base::env_set("XDG_STATE_HOME")
                    .unwrap_or_else(|| format!("{}/.local/state", fleet_base::var("HOME")));
                PathBuf::from(base).join("boot-cause")
            },
            PathBuf::from,
        );
        let path = |k: &str, d: &str| PathBuf::from(fleet_base::var_or(k, d));
        Ok(Cfg {
            host,
            dir,
            state,
            pstore: path("BOOT_CAUSE_PSTORE", "/var/lib/systemd/pstore"),
            power: path("BOOT_CAUSE_POWER", "/sys/class/power_supply"),
            thermal: sensor_root("BOOT_CAUSE_THERMAL", "/sys/class/thermal"),
            hwmon: sensor_root("BOOT_CAUSE_HWMON", "/sys/class/hwmon"),
            boot_id: fleet_base::env_set("BOOT_CAUSE_BOOT_ID")
                .unwrap_or_else(|| cat(Path::new("/proc/sys/kernel/random/boot_id"))),
        })
    }

    fn rec(&self) -> String {
        format!("{}/{}.jsonl", self.dir, self.host)
    }
}

/// A sysfs root the temperature is read under; a test points it at a fixture tree.
fn sensor_root(key: &str, default: &str) -> PathBuf {
    PathBuf::from(fleet_base::var_or(key, default))
}

pub fn cli(args: &[String]) -> i32 {
    // tctl reads sysfs only, so it needs none of the record's store or state paths.
    if args.first().map(String::as_str) == Some("tctl") {
        println!("{}", tctl());
        return 0;
    }
    let cfg = match Cfg::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return EX_USAGE;
        }
    };
    let done = |r: Result<(), String>| match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("boot-cause: {e}");
            1
        }
    };
    match args.first().map(String::as_str) {
        Some("sample") => done(cmd_sample(&cfg)),
        Some("record") => done(cmd_record(&cfg)),
        Some("last") => cmd_last(&cfg, args.get(1).map(String::as_str)),
        _ => {
            eprint!("{USAGE}");
            EX_USAGE
        }
    }
}

/// `$(cat file)`: its text with the trailing newlines cut, empty when it cannot be read.
fn cat(p: &Path) -> String {
    let b = fs::read(p).unwrap_or_default();
    String::from_utf8_lossy(&b)
        .trim_end_matches('\n')
        .to_string()
}

/// A program's stdout as `$(...)` keeps it, and its exit code.
fn run(cmd: &mut Command) -> (i32, String) {
    let (rc, out) = fleet_base::code_and_out(cmd);
    (rc, out.trim_end_matches('\n').to_string())
}

/// `tail -n n` of a file's text: its last `n` lines, a last line with no newline counted as one.
fn tail(text: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut seen = 0;
    for (i, b) in body.bytes().enumerate().rev() {
        if b == b'\n' {
            seen += 1;
            if seen == n {
                return &text[i + 1..];
            }
        }
    }
    text
}

/// The lines a here-string of `text` gives (`<<<"$x"`): one empty line for empty text.
fn lines(text: &str) -> Vec<&str> {
    text.split('\n').collect()
}

/// The last `n` of `lines(text)`, as `tail -n n <<<"$text"`.
fn last_lines(text: &str, n: usize) -> Vec<&str> {
    let all = lines(text);
    all[all.len().saturating_sub(n)..].to_vec()
}

/// The entries of `dir` whose names start with `prefix`, as the glob `"$dir"/<prefix>*` lists them:
/// no dot files, in the locale's order.
fn glob(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(prefix) && !n.starts_with('.'))
        .collect();
    names.sort_by(|a, b| fleet_base::ere::collate(a, b));
    names.into_iter().map(|n| dir.join(n)).collect()
}

/// [`read_tctl`] under this machine's sysfs roots, the env's when a test sets them.
pub(crate) fn tctl() -> String {
    let hwmon = sensor_root("BOOT_CAUSE_HWMON", "/sys/class/hwmon");
    read_tctl(
        &hwmon,
        &sensor_root("BOOT_CAUSE_THERMAL", "/sys/class/thermal"),
    )
}

/// The one CPU temperature reader (`boot-cause tctl`, which cpu-temp.sh's `read_tctl` runs): Tctl from the k10temp hwmon (AMD), else the hottest thermal zone,
/// else `-`, in C to one decimal. An AMD desktop has no thermal zones, only hwmon. A zone that answers
/// a read with EINVAL reads as empty, and some ACPI zones report a negative sentinel: both are skipped.
fn read_tctl(hwmon: &Path, thermal: &Path) -> String {
    let tenth = |milli: f64| format!("{:.1}", milli / 1000.0);
    for h in glob(hwmon, "hwmon") {
        if cat(&h.join("name")) != "k10temp" {
            continue;
        }
        let v = cat(&h.join("temp1_input"));
        if let (true, Ok(n)) = (agent_core::digits(&v), v.parse::<f64>()) {
            return tenth(n);
        }
    }
    let max = glob(thermal, "thermal_zone")
        .iter()
        .map(|z| cat(&z.join("temp")))
        .filter(|v| agent_core::digits(v))
        .filter_map(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .max();
    max.map_or_else(|| "-".to_string(), |m| tenth(m as f64))
}

/// The bash's `^[0-9]+([.][0-9]+)?$`: a number of degrees.
fn degrees(s: &str) -> bool {
    match s.split_once('.') {
        Some((a, b)) => agent_core::digits(a) && agent_core::digits(b),
        None => agent_core::digits(s),
    }
}

/// `IFS=$'\t' read -r a b c`: the first line split on tabs, runs of tabs as one (a tab is IFS
/// whitespace), the rest of the line in the last.
fn read3(u: &str) -> (String, String, String) {
    let line = u.split('\n').next().unwrap_or("").trim_matches('\t');
    let (a, rest) = line.split_once('\t').unwrap_or((line, ""));
    let rest = rest.trim_start_matches('\t');
    let (b, c) = rest.split_once('\t').unwrap_or((rest, ""));
    (
        a.to_string(),
        b.to_string(),
        c.trim_start_matches('\t').to_string(),
    )
}

/// A program under `timeout UPS_TIMEOUT`.
fn ups_run(args: &[&str]) -> (i32, String) {
    run(Command::new("timeout").arg(UPS_TIMEOUT).args(args))
}

/// apcaccess's report as `awk -F': *'` read it: name, status and the charge's number, or `None`
/// with no status.
fn apc_fields(report: &str) -> Option<String> {
    let (mut name, mut status, mut charge) = ("", "", "");
    for line in report.lines() {
        // awk's $1 and $2 on the separator ": *".
        let (f1, rest) = line.split_once(':').unwrap_or((line, ""));
        let rest = rest.trim_start_matches(' ');
        let f2 = rest.split_once(':').map_or(rest, |(a, _)| a);
        if f1.starts_with("STATUS") {
            status = f2;
        } else if f1.starts_with("BCHARGE") {
            charge = f2.split_whitespace().next().unwrap_or("");
        } else if f1.starts_with("UPSNAME") {
            name = f2;
        }
    }
    (!status.is_empty()).then(|| format!("{name}\t{status}\t{charge}"))
}

/// `name<TAB>status<TAB>charge%` from NUT or apcupsd, else `None`. Tab-separated because a NUT status
/// is several words ("OB DISCHRG") and a name can hold a space.
fn ups_state() -> Option<String> {
    if fleet_base::which("upsc").is_some() {
        let (rc, out) = ups_run(&["upsc", "-l"]);
        let u = out.split('\n').next().unwrap_or("");
        if rc == 0 && !u.is_empty() {
            let status = ups_run(&["upsc", u, "ups.status"]).1;
            let charge = ups_run(&["upsc", u, "battery.charge"]).1;
            return Some(format!("{u}\t{status}\t{charge}"));
        }
    }
    if fleet_base::which("apcaccess").is_some() {
        let (rc, out) = ups_run(&["apcaccess"]);
        return apc_fields(&out).filter(|_| rc == 0);
    }
    None
}

/// True for a NUT word (OB, LB) or an apcupsd one (ONBATT, LOWBATT).
fn ups_on_battery(status: &str) -> bool {
    status
        .split_whitespace()
        .any(|w| matches!(w, "OB" | "LB" | "ONBATT" | "LOWBATT"))
}

/// `uname -r`, as the kernel gives it.
fn kernel_release() -> String {
    cat(Path::new("/proc/sys/kernel/osrelease"))
}

/// AC online (true, false, or null with no mains supply), battery percent text, battery status:
/// a wireless mouse or controller battery is scope Device, not this host's power.
fn power(dir: &Path) -> (Value, Option<String>, String) {
    let (mut ac, mut pct, mut status) = (Value::Null, None, String::new());
    for d in glob(dir, "") {
        if !agent_core::paths::readable(&d.join("type")) || cat(&d.join("scope")) == "Device" {
            continue;
        }
        match cat(&d.join("type")).as_str() {
            "Mains" if agent_core::paths::readable(&d.join("online")) => {
                if cat(&d.join("online")) == "1" {
                    ac = Value::Bool(true);
                } else if ac != Value::Bool(true) {
                    ac = Value::Bool(false);
                }
            }
            "Battery" => {
                if agent_core::paths::readable(&d.join("capacity")) {
                    pct = Some(cat(&d.join("capacity")));
                }
                if agent_core::paths::readable(&d.join("status")) {
                    status = cat(&d.join("status"));
                }
            }
            _ => {}
        }
    }
    (ac, pct, status)
}

fn cmd_sample(c: &Cfg) -> Result<(), String> {
    fs::create_dir_all(&c.state).map_err(|_| format!("cannot create {}", c.state.display()))?;
    let (ac, pct, bat_status) = power(&c.power);
    let temp = read_tctl(&c.hwmon, &c.thermal);
    let ups = ups_state().map_or_else(
        || (String::new(), String::new(), String::new()),
        |u| read3(&u),
    );
    let load = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let load = load
        .lines()
        .next()
        .unwrap_or("")
        .split(' ')
        .next()
        .unwrap_or("");
    let failed = || "sample failed".to_string();
    let bat = match pct {
        Some(p) => json::parse(&p).ok_or_else(failed)?,
        None => Value::Null,
    };
    let line = Value::obj(vec![
        ("epoch", Value::Num(fleet_base::clock::now() as f64)),
        ("boot_id", json::text(&c.boot_id)),
        ("ac_online", ac),
        ("battery_pct", bat),
        ("battery_status", json::text(&bat_status)),
        (
            "cpu_temp_c",
            json::tonumber(&temp)
                .and_then(|v| v.as_f64())
                .map_or(Value::Null, Value::Num),
        ),
        ("load1", json::tonumber(load).ok_or_else(failed)?),
        ("kernel", json::text(&kernel_release())),
        (
            "ups",
            if ups.1.is_empty() {
                Value::Null
            } else {
                Value::obj(vec![
                    ("name", json::text(&ups.0)),
                    ("status", json::text(&ups.1)),
                    ("charge_pct", json::tonumber(&ups.2).unwrap_or(Value::Null)),
                ])
            },
        ),
    ])
    .to_json();
    let log = c.state.join("samples.log");
    let old = fleet_store::store::read_or_set_aside(&log)
        .ok_or_else(|| format!("cannot read {}", log.display()))?;
    let body = format!("{}{line}\n", tail(&old, SAMPLE_KEEP - 1));
    agent_core::files::replace(&log, body)
        .map_err(|e| format!("cannot write {}: {e}", log.display()))
}

/// `journalctl -b -1 <args> --no-pager`, stderr dropped.
fn journal(args: &[&str]) -> (i32, String) {
    run(Command::new("journalctl")
        .args(["-b", "-1"])
        .args(args)
        .arg("--no-pager"))
}

/// Whether the record holds a line for this boot, as `jq -e 'select(.boot_id == $b)'`: a line
/// that is not JSON makes jq fail, so it answers no.
fn recorded(rec: &str, boot_id: &str) -> bool {
    let Ok(text) = fs::read_to_string(rec) else {
        return false;
    };
    let mut hit = false;
    for v in json::stream(&text) {
        let Ok((v, _)) = v else { return false };
        match json::index(&v, "boot_id") {
            Ok(b) => hit |= b.as_str() == Some(boot_id),
            Err(_) => return false,
        }
    }
    hit
}

/// `.epoch` of a sample line, an error for a line that is no object or null.
fn epoch_of(v: &Value) -> Result<&Value, String> {
    json::index(v, "epoch")
}

/// The newest sample from before this boot (the timer may have written this boot's first one
/// already), taken within SAMPLE_FRESH of the log's end; an older one is a gap, not evidence.
fn fresh_sample(log: &str, boot: i64, last: i64) -> Option<Value> {
    let mut found = None;
    for v in json::stream(log) {
        let Ok((v, _)) = v else { break };
        let Ok(e) = epoch_of(&v) else { continue };
        if json::cmp(e, &Value::Num(boot as f64)) != Ordering::Less {
            continue;
        }
        // `$e - .epoch` fails for anything but a number, which drops that line.
        if e.as_f64().is_some_and(|e| last as f64 - e <= SAMPLE_FRESH) {
            found = Some(v);
        }
    }
    found
}

/// How many OTHER hosts booted within CO_WINDOW of this one, from a node_boot_time_seconds answer;
/// `None` for one the jq would fail on. The raw series carries only instance and job, so this
/// host's own is the one whose value IS the boot epoch (node_exporter reads the same /proc/stat
/// btime the epoch comes from).
fn co_count(body: &str, boot: i64) -> Option<usize> {
    let v = json::parse(body)?;
    let result = json::index(json::index(&v, "data").ok()?, "result").ok()?;
    let items: Vec<&Value> = match result {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => return None,
    };
    let b = boot as f64;
    let w = CO_WINDOW as f64;
    let mut inst = Vec::new();
    for it in items {
        let val = match json::index(it, "value").ok()? {
            Value::Arr(a) => a.get(1).cloned().unwrap_or(Value::Null),
            Value::Null => Value::Null,
            _ => return None,
        };
        let n = match &val {
            Value::Str(s) => json::tonumber(s)?.as_f64()?,
            other => other.as_f64()?,
        };
        if n >= b - w && n <= b + w && n != b {
            let m = json::index(it, "metric").ok()?;
            inst.push(json::index(m, "instance").ok()?.clone());
        }
    }
    Some(json::unique(inst).len())
}

/// co_count over Prometheus, as `PROM_TIMEOUT=10 prom_q node_boot_time_seconds` asked it.
fn co_reboot(boot: i64) -> Option<usize> {
    let base =
        agent_core::prom::config("CC_PROM_URL").unwrap_or_else(|| super::PROM_FALLBACK.into());
    let body =
        agent_core::prom::api(&base, "query", &[("query", "node_boot_time_seconds")]).ok()?;
    co_count(&body, boot)
}

/// The pstore files changed after `after`, as `find -mindepth 1 -newermt @after | awk 'NR<=3'`.
fn pstore_since(dir: &Path, after: i64, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if out.len() >= 3 {
            return;
        }
        let p = e.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.mtime() > after || (m.mtime() == after && m.mtime_nsec() > 0) {
            out.push(p.display().to_string());
        }
        if m.is_dir() {
            pstore_since(&p, after, out);
        }
    }
}

/// The cause a kernel fault line names.
fn fault_cause(fault: &str) -> &'static str {
    if fault.contains("Out of memory") || fault.contains("Killed process") {
        "out-of-memory"
    } else if fault.contains("critical") || fault.contains("thermal") {
        "thermal-shutdown"
    } else if fault.contains("NVRM") || fault.contains("amdgpu") {
        "gpu-fault"
    } else {
        "kernel-fault"
    }
}

/// jq's `max`: the last of the greatest.
fn jq_max(vals: &[Value]) -> Option<&Value> {
    vals.iter().fold(None, |m: Option<&Value>, v| match m {
        Some(m) if json::cmp(v, m) == Ordering::Less => Some(m),
        _ => Some(v),
    })
}

/// "peak over the last N samples: load L, CPU T C" over the samples from before this boot, `None`
/// when there are none or the log is not all JSON.
fn peak(log: &str, boot: i64) -> Option<String> {
    let vals = json::slurp(log, "samples.log").ok()?;
    let mut before = Vec::new();
    for v in &vals {
        if json::cmp(epoch_of(v).ok()?, &Value::Num(boot as f64)) == Ordering::Less {
            before.push(v);
        }
    }
    if before.is_empty() {
        return None;
    }
    let loads: Vec<Value> = before
        .iter()
        .map(|s| {
            Some(s.at("load1"))
                .filter(|v| v.truthy())
                .cloned()
                .unwrap_or(Value::Num(0.0))
        })
        .collect();
    let temps: Vec<Value> = before
        .iter()
        .map(|s| s.at("cpu_temp_c").clone())
        .filter(Value::truthy)
        .collect();
    Some(format!(
        "peak over the last {} samples: load {}, CPU {} C",
        before.len(),
        jq_max(&loads).map_or_else(|| "null".into(), Value::text),
        jq_max(&temps).map_or_else(|| "unread".into(), Value::text)
    ))
}

/// "U of N": the recorded boots on `kernel`, plus this one, and how many ended unclean; `1 of 1`
/// when the record cannot be read.
fn kernel_runs(rec: &str, kernel: &str) -> String {
    let count = || -> Option<(usize, usize)> {
        let vals = json::slurp(&fs::read_to_string(rec).ok()?, "record").ok()?;
        let (mut on, mut unclean) = (0, 0);
        for v in &vals {
            let prev = json::index(v, "previous").ok()?;
            if json::index(prev, "kernel").ok()?.as_str() == Some(kernel) {
                on += 1;
                if prev.at("shutdown").as_str() == Some("unclean") {
                    unclean += 1;
                }
            }
        }
        Some((unclean, on))
    };
    let (u, n) = count().unwrap_or((0, 0));
    format!("{} of {}", u + 1, n + 1)
}

/// What the classifier found, for write_record.
#[derive(Default)]
struct Found {
    cause: &'static str,
    confidence: &'static str,
    shutdown: &'static str,
    last_epoch: i64,
    gap_s: i64,
    kernel: String,
    evidence: Vec<String>,
    gaps: Vec<String>,
    sample: Option<Value>,
    body: String,
    co: Option<usize>,
}

/// The FLEET_HOT_TCTL threshold, checked here and not at the top of the run: a bad one must not
/// stop the sample timer too.
fn hot_threshold() -> Result<String, String> {
    let hot = fleet_base::env_set("FLEET_HOT_TCTL").unwrap_or_else(|| HOT_DEFAULT.to_string());
    if !degrees(&hot) {
        return Err(format!(
            "FLEET_HOT_TCTL must be a number of degrees C, not '{hot}'"
        ));
    }
    Ok(hot)
}

/// The boot's epoch as text: the test override, else btime from /proc/stat.
fn boot_epoch_text() -> String {
    fleet_base::env_set("BOOT_CAUSE_BOOT_EPOCH").unwrap_or_else(|| {
        fs::read_to_string("/proc/stat")
            .unwrap_or_default()
            .lines()
            .find_map(|l| {
                let mut w = l.split_whitespace();
                (w.next() == Some("btime")).then(|| w.next().unwrap_or("").to_string())
            })
            .unwrap_or_default()
    })
}

/// Read the dead boot's journal tail into `f`; false (with the verdict set) when there is none.
fn read_journal_tail(f: &mut Found, boot: i64) -> bool {
    let (rc, tail_unix) = journal(&["-n", TAIL_LINES, "-o", "short-unix"]);
    if rc != 0 || tail_unix.is_empty() {
        f.gaps.push(GAP_NO_JOURNAL.into());
        (f.cause, f.confidence, f.shutdown) = ("previous-boot-not-in-journal", "none", "unknown");
        return false;
    }
    let last_line = tail_unix.rsplit('\n').next().unwrap_or("");
    let stamp = last_line.split('.').next().unwrap_or("");
    f.last_epoch = if agent_core::digits(stamp) {
        stamp.parse().unwrap_or(0)
    } else {
        0
    };
    f.gap_s = boot - f.last_epoch;
    f.body = journal(&["-n", TAIL_LINES, "-o", "cat"]).1;
    true
}

/// Clean or unclean, from the last lines of the journal.
fn classify_shutdown(f: &mut Found) {
    let ending = last_lines(&f.body, SHUT_LINES);
    let any = |re: &str| {
        let re = Ere::new(re);
        ending.iter().any(|l| re.is_match(l))
    };
    let (shutdown, cause, confidence) = if any(REBOOT_RE) {
        ("clean", "clean-reboot", "high")
    } else if any(HALT_RE) {
        ("clean", "clean-shutdown", "high")
    } else {
        ("unclean", f.cause, f.confidence)
    };
    (f.shutdown, f.cause, f.confidence) = (shutdown, cause, confidence);
}

/// The kernel it ran, on every record, so a run of deaths on one kernel shows (2026-11-19: every boot on
/// 7.3.5 died, the 7.3.4 boot before it ran 40 h clean).
fn set_kernel(f: &mut Found, sample: &Value) {
    f.kernel = json::truthy_text(sample.at("kernel"));
    if f.kernel.is_empty() {
        // No fresh sample: the dead boot's own kernel banner, when the journal still holds its start.
        let banner = journal(&["-k", "-o", "cat"]).1;
        f.kernel = banner
            .lines()
            .find(|l| l.starts_with("Linux version "))
            .and_then(|l| l.split_whitespace().nth(2))
            .unwrap_or("")
            .to_string();
    }
}

/// The UPS status in the last sample, empty when it had none.
fn sample_ups_status(sample: &Value) -> String {
    match sample.at("ups") {
        u @ Value::Obj(_) => json::truthy_text(u.at("status")),
        _ => String::new(),
    }
}

/// Name the cause of an unclean end, strongest evidence first.
fn pick_cause(f: &mut Found, sample: &Value, hot: &str, pst: &[String], fault: Option<&str>) {
    // not `// empty`: false is the on-battery reading
    let sample_ac = match sample.at("ac_online") {
        Value::Null => String::new(),
        v => v.text(),
    };
    let sample_pct = json::truthy_text(sample.at("battery_pct"));
    let sample_ups = sample_ups_status(sample);
    let hot_v = json::parse(hot).unwrap_or(Value::Null);
    let cpu = Some(sample.at("cpu_temp_c"))
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or(Value::Num(0.0));
    if !pst.is_empty() {
        (f.cause, f.confidence) = ("kernel-panic", "high");
        f.evidence
            .push(format!("pstore dump saved at this boot: {}", pst.join(" ")));
    } else if !sample_ups.is_empty() && ups_on_battery(&sample_ups) {
        (f.cause, f.confidence) = ("ups-on-battery", "high");
        f.evidence
            .push(format!("last UPS sample read status {sample_ups}"));
    } else if sample_ac == "false" && sample_pct.parse::<i64>().is_ok_and(|p| p <= BATTERY_LOW) {
        (f.cause, f.confidence) = ("battery-exhausted", "high");
        f.evidence
            .push(format!("last sample: on battery at {sample_pct}%"));
    } else if let Some(fault) = fault {
        (f.cause, f.confidence) = (fault_cause(fault), "medium");
        f.evidence
            .push(format!("kernel log before the end: {fault}"));
    } else if f.co.is_some_and(|n| n >= CO_MIN) {
        (f.cause, f.confidence) = ("house-power-event", "medium");
        f.evidence.push(format!(
            "{} other hosts booted within {} min of this one",
            f.co.unwrap_or(0),
            CO_WINDOW / 60
        ));
    } else if json::cmp(&cpu, &hot_v) != Ordering::Less {
        (f.cause, f.confidence) = ("thermal-suspect", "medium");
        f.evidence.push(format!(
            "last sample read the CPU at {} C, at or over the {hot} C throttle point, with no other cause",
            sample.at("cpu_temp_c").text()
        ));
    } else {
        (f.cause, f.confidence) = ("silent-death", "low");
        f.evidence.push(SILENT.into());
    }
}

/// Gaps and supporting evidence added after the cause is named.
fn add_context(f: &mut Found, rec: &str, log: Option<&str>, boot: i64, sample_ups: &str) {
    if f.sample.is_none() {
        f.gaps.push(GAP_NO_SAMPLE.into());
    } else if sample_ups.is_empty() {
        f.gaps.push(GAP_NO_UPS.into());
    }
    if let Some(Value::Obj(kv)) = &f.sample {
        if matches!(f.cause, "silent-death" | "thermal-suspect") {
            let kept = kv
                .iter()
                .filter(|(k, _)| k != "boot_id" && k != "host")
                .cloned()
                .collect();
            f.evidence
                .push(format!("last sample: {}", Value::Obj(kept).to_json()));
        }
    }
    if let (Some(p), Some(_)) = (log.and_then(|l| peak(l, boot)), &f.sample) {
        f.evidence.push(p);
    }
    if !f.kernel.is_empty() {
        f.evidence.push(format!(
            "kernel {}: {} recorded boots on it ended unclean",
            f.kernel,
            kernel_runs(rec, &f.kernel)
        ));
    }
}

/// Explain an unclean end: gather the kernel log, pstore and co-boots, then name the cause.
fn diagnose_unclean(c: &Cfg, rec: &str, f: &mut Found, log: Option<&str>, boot: i64, hot: &str) {
    let sample = f.sample.clone().unwrap_or(Value::Null);
    f.evidence.push(format!(
        "journal stopped at {} with no shutdown target; {} min before this boot",
        fleet_base::clock::local_zoned(f.last_epoch),
        f.gap_s / 60
    ));
    let kern = journal(&["-k", "-n", KERN_LINES, "-o", "cat"]).1;
    let mut pst = Vec::new();
    pstore_since(&c.pstore, f.last_epoch - PSTORE_SLACK, &mut pst);
    let fault_re = Ere::icase(FAULT_RE);
    let fault = lines(&kern)
        .into_iter()
        .rev()
        .find(|l| fault_re.is_match(l));
    f.co = co_reboot(boot);
    if f.co.is_none() {
        f.gaps.push(GAP_NO_PROM.into());
    }
    pick_cause(f, &sample, hot, &pst, fault);
    add_context(f, rec, log, boot, &sample_ups_status(&sample));
}

fn cmd_record(c: &Cfg) -> Result<(), String> {
    if fleet_base::which("journalctl").is_none() {
        return Err("journalctl not found".into());
    }
    let hot = hot_threshold()?;
    fs::create_dir_all(&c.dir).map_err(|_| format!("cannot create {}", c.dir))?;
    let rec = c.rec();
    // One record per boot: the user manager can restart inside a boot, and this runs again.
    if recorded(&rec, &c.boot_id) {
        println!("boot-cause: this boot is already recorded");
        return Ok(());
    }
    let now = fleet_base::clock::now();
    let boot_text = boot_epoch_text();
    let boot: i64 = boot_text.trim().parse().unwrap_or(0);
    let mut f = Found::default();
    if !read_journal_tail(&mut f, boot) {
        return write_record(c, &rec, now, &boot_text, &f);
    }
    classify_shutdown(&mut f);

    let log = fs::read_to_string(c.state.join("samples.log")).ok();
    f.sample = log
        .as_deref()
        .and_then(|l| fresh_sample(l, boot, f.last_epoch));
    let sample = f.sample.clone().unwrap_or(Value::Null);
    set_kernel(&mut f, &sample);

    if f.shutdown != "unclean" {
        f.evidence
            .push("the previous boot ended on a shutdown target".into());
        return write_record(c, &rec, now, &boot_text, &f);
    }
    diagnose_unclean(c, &rec, &mut f, log.as_deref(), boot, &hot);
    write_record(c, &rec, now, &boot_text, &f)
}

/// Each item split on its newlines, empty ones dropped, as `printf '%s\n' | jq -R . | jq -s`
/// with `select(. != "")` builds the list.
fn text_list(items: &[String]) -> Value {
    Value::Arr(
        items
            .join("\n")
            .split('\n')
            .filter(|s| !s.is_empty())
            .map(json::text)
            .collect(),
    )
}

/// The record line for what the classifier found.
fn record_line(c: &Cfg, now: i64, boot: Value, f: &Found) -> String {
    Value::obj(vec![
        ("host", json::text(&c.host)),
        ("boot_id", json::text(&c.boot_id)),
        ("recorded_epoch", Value::Num(now as f64)),
        ("boot_epoch", boot),
        (
            "previous",
            Value::obj(vec![
                ("shutdown", json::text(f.shutdown)),
                ("last_log_epoch", Value::Num(f.last_epoch as f64)),
                ("gap_s", Value::Num(f.gap_s as f64)),
                ("kernel", json::str_or_null(&f.kernel)),
            ]),
        ),
        ("cause", json::text(f.cause)),
        ("confidence", json::text(f.confidence)),
        ("evidence", text_list(&f.evidence)),
        ("gaps", text_list(&f.gaps)),
        ("hosts_rebooted_with", f.co.map_or(Value::Null, json::count)),
        ("last_sample", f.sample.clone().unwrap_or(Value::Null)),
        (
            "last_log",
            Value::Arr(
                last_lines(&f.body, KEEP_LINES)
                    .into_iter()
                    .map(json::text)
                    .collect(),
            ),
        ),
    ])
    .to_json()
}

/// Append the record and say the cause.
fn write_record(c: &Cfg, rec: &str, now: i64, boot_text: &str, f: &Found) -> Result<(), String> {
    let fail = || format!("could not write {rec}");
    let boot = json::parse(boot_text).ok_or_else(fail)?;
    let line = record_line(c, now, boot, f);
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(rec)
        .and_then(|mut fh| writeln!(fh, "{line}"))
        .map_err(|_| fail())?;
    println!(
        "boot-cause: previous boot ended {} ({}): {}",
        f.cause,
        f.confidence,
        f.evidence.first().map_or("", String::as_str)
    );
    Ok(())
}

/// jq's `strftime("%F %T")` on a number (UTC); an error for anything else.
fn utc_stamp(v: &Value) -> Result<String, String> {
    let t = v
        .as_f64()
        .ok_or("strftime/1 requires parsed datetime inputs")?;
    Ok(fleet_base::clock::utc_iso(t.floor() as i64)[..19].replacen('T', " ", 1))
}

/// jq's `"text" + v`: a string joins, null adds nothing, anything else is an error.
fn plus(s: &str, v: &Value) -> Result<String, String> {
    match v {
        Value::Str(t) => Ok(format!("{s}{t}")),
        Value::Null => Ok(s.to_string()),
        other => Err(format!(
            "string ({}) and {} cannot be added",
            json::quote(s),
            other.to_json()
        )),
    }
}

/// The lines `last` prints for one record, pushed as they come so an error keeps what came before it.
fn render(v: &Value, out: &mut Vec<String>) -> Result<(), String> {
    let mut l = plus(
        "boot ",
        &Value::Str(utc_stamp(json::index(v, "boot_epoch")?)?),
    )?;
    l = plus(&l, &Value::Str(" UTC: the boot before it ended ".into()))?;
    l = plus(&l, json::index(v, "cause")?)?;
    l = plus(&l, &Value::Str(" (".into()))?;
    l = plus(&l, json::index(v, "confidence")?)?;
    out.push(format!("{l})"));
    let prev = json::index(v, "previous")?;
    let last = json::index(prev, "last_log_epoch")?;
    if json::cmp(last, &Value::Num(0.0)) == Ordering::Greater {
        let gap = json::index(prev, "gap_s")?.text();
        out.push(format!(
            "previous log stopped {} UTC, {gap} s before this boot",
            utc_stamp(last)?
        ));
    }
    for e in crate::sessions::prs_store::each(json::index(v, "evidence")?)? {
        out.push(plus("  evidence: ", e)?);
    }
    for g in crate::sessions::prs_store::each(json::index(v, "gaps")?)? {
        out.push(plus("  gap: ", g)?);
    }
    let log = json::index(v, "last_log")?;
    if log.truthy() {
        for l in crate::sessions::prs_store::each(log)? {
            out.push(plus("  | ", l)?);
        }
    }
    Ok(())
}

fn cmd_last(c: &Cfg, flag: Option<&str>) -> i32 {
    let rec = c.rec();
    let text = fs::read_to_string(&rec).unwrap_or_default();
    if fs::metadata(&rec).map_or(true, |m| m.len() == 0) {
        eprintln!("boot-cause: no record yet at {rec}");
        return 1;
    }
    let row = tail(&text, 1).trim_end_matches('\n');
    if flag == Some("--json") {
        println!("{row}");
        return 0;
    }
    let mut stdout = std::io::stdout().lock();
    for v in json::stream(row) {
        let Ok((v, _)) = v else {
            eprintln!("jq: error (at <stdin>:1): the newest record at {rec} is not JSON");
            return 2; // mechanism: jq's exit for input it cannot parse
        };
        let mut out = Vec::new();
        let r = render(&v, &mut out);
        for l in out {
            let _ = writeln!(stdout, "{l}");
        }
        if let Err(e) = r {
            eprintln!("jq: error (at <stdin>:1): {e}");
            return 5; // mechanism: jq's exit for a runtime error
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn the_throttle_point_default_comes_from_cpu_temp_sh() {
        assert!(degrees(HOT_DEFAULT), "{HOT_DEFAULT:?}");
    }

    #[test]
    fn degrees_take_a_whole_or_decimal_number_only() {
        assert!(degrees("95") && degrees("92.5"));
        assert!(!degrees("95C") && !degrees("") && !degrees(".5") && !degrees("9."));
    }

    #[test]
    fn tail_keeps_the_last_lines_and_a_last_line_without_a_newline() {
        assert_eq!(tail("a\nb\nc\n", 2), "b\nc\n");
        assert_eq!(tail("a\nb\nc", 2), "b\nc");
        assert_eq!(tail("a\n", 9), "a\n");
        assert_eq!(tail("", 9), "");
        assert_eq!(last_lines("", 15), vec![""]);
        assert_eq!(last_lines("a\nb\nc", 2), vec!["b", "c"]);
    }

    #[test]
    fn read_folds_runs_of_tabs_as_bash_read_does() {
        assert_eq!(
            read3("myups\tOB DISCHRG\t61"),
            ("myups".into(), "OB DISCHRG".into(), "61".into())
        );
        // An empty status lets the charge slide into its place, as `read` did.
        assert_eq!(
            read3("myups\t\t61"),
            ("myups".into(), "61".into(), String::new())
        );
    }

    #[test]
    fn ups_battery_words_are_whole_words() {
        assert!(ups_on_battery("OB DISCHRG") && ups_on_battery("ONBATT ") && ups_on_battery("LB"));
        assert!(!ups_on_battery("ONLINE") && !ups_on_battery("OL CHRG") && !ups_on_battery("OBX"));
    }

    #[test]
    fn apcaccess_gives_name_status_and_the_charge_number() {
        let r = "UPSNAME  : rack\nSTATUS   : ONBATT \nBCHARGE  : 61.0 Percent\nDATE     : 2026-01-01 12:00:00\n";
        assert_eq!(apc_fields(r).as_deref(), Some("rack\tONBATT \t61.0"));
        assert_eq!(apc_fields("UPSNAME  : rack\n"), None);
    }

    #[test]
    fn co_reboot_counts_other_hosts_in_the_window_not_this_one() {
        let body = r#"{"status":"success","data":{"result":[
            {"metric":{"instance":"self:9100"},"value":[0,"1795000600"]},
            {"metric":{"instance":"b:9100"},"value":[0,"1795000580"]},
            {"metric":{"instance":"b:9100"},"value":[0,"1795000581"]},
            {"metric":{"instance":"c:9100"},"value":[0,"1795001200"]},
            {"metric":{"instance":"d:9100"},"value":[0,"1790000000"]}]}}"#;
        assert_eq!(co_count(body, 1795000600), Some(2));
        assert_eq!(
            co_count(r#"{"data":{"result":[{"value":[0,"x"]}]}}"#, 1),
            None
        );
        assert_eq!(co_count(r#"{"data":null}"#, 1), None);
    }

    #[test]
    fn fault_lines_name_their_cause() {
        assert_eq!(
            fault_cause("Out of memory: Killed process 1 (x)"),
            "out-of-memory"
        );
        assert_eq!(fault_cause("NVRM: Xid (PCI:0000:01:00): 79"), "gpu-fault");
        assert_eq!(
            fault_cause("thermal thermal_zone0: critical temperature reached"),
            "thermal-shutdown"
        );
        assert_eq!(fault_cause("Kernel panic - not syncing"), "kernel-fault");
        assert!(Ere::icase(FAULT_RE).is_match("amdgpu: ring gfx timeout, signaled seq=1"));
        assert!(!Ere::icase(FAULT_RE).is_match("app: working"));
    }

    #[test]
    fn shutdown_targets_match_reboot_and_power_off_lines() {
        assert!(Ere::new(REBOOT_RE).is_match("Reached target System Reboot."));
        assert!(Ere::new(HALT_RE).is_match("Reached target System Power Off."));
        assert!(Ere::new(HALT_RE).is_match("Reached target Power-Off"));
        // Case sensitive, as the bash grep -E was.
        assert!(!Ere::new(HALT_RE).is_match("Reached target Poweroff"));
        assert!(!Ere::new(HALT_RE).is_match("Stopped target Basic System."));
    }

    #[test]
    fn the_fresh_sample_is_the_newest_before_boot_within_the_window() {
        let log = r#"{"epoch":1795000590,"ac_online":false}
{"epoch":1795000620,"ac_online":true}
{"epoch":null}
"#;
        let s = fresh_sample(log, 1795000600, 1795000000).unwrap();
        assert_eq!(s.at("epoch").to_json(), "1795000590");
        assert!(fresh_sample(log, 1795000600, 1795010000).is_none());
    }

    #[test]
    fn peak_reads_load_and_cpu_over_the_samples_before_boot() {
        let log = r#"{"epoch":1,"load1":39.4,"cpu_temp_c":70}
{"epoch":2,"load1":22,"cpu_temp_c":81}
{"epoch":9,"load1":99,"cpu_temp_c":99}
"#;
        assert_eq!(
            peak(log, 5).as_deref(),
            Some("peak over the last 2 samples: load 39.4, CPU 81 C")
        );
        assert_eq!(
            peak(r#"{"epoch":1,"load1":1,"cpu_temp_c":null}"#, 5).as_deref(),
            Some("peak over the last 1 samples: load 1, CPU unread C")
        );
        assert_eq!(peak(log, 0), None);
    }

    #[test]
    fn read_tctl_prefers_k10temp_then_the_hottest_zone() {
        let d = Scratch::new("boot-cause-tctl");
        let (hw, th) = (d.0.join("hwmon"), d.0.join("thermal"));
        write(&th.join("thermal_zone0/temp"), "51000\n");
        write(&th.join("thermal_zone1/temp"), "");
        write(&th.join("thermal_zone2/temp"), "-1000\n");
        assert_eq!(read_tctl(&hw, &th), "51.0");
        write(&hw.join("hwmon0/name"), "nvme\n");
        write(&hw.join("hwmon0/temp1_input"), "99000\n");
        write(&hw.join("hwmon1/name"), "k10temp\n");
        write(&hw.join("hwmon1/temp1_input"), "88500\n");
        assert_eq!(read_tctl(&hw, &th), "88.5");
        assert_eq!(read_tctl(&d.0.join("none"), &d.0.join("none")), "-");
    }

    #[test]
    fn power_skips_device_batteries_and_other_supplies() {
        let d = Scratch::new("boot-cause-power");
        write(&d.0.join("AC0/type"), "Mains\n");
        write(&d.0.join("AC0/online"), "1\n");
        write(&d.0.join("BAT0/type"), "Battery\n");
        write(&d.0.join("BAT0/capacity"), "90\n");
        write(&d.0.join("BAT0/status"), "Discharging\n");
        write(&d.0.join("mouse/type"), "Battery\n");
        write(&d.0.join("mouse/capacity"), "3\n");
        write(&d.0.join("mouse/scope"), "Device\n");
        write(&d.0.join("usb0/type"), "USB\n");
        write(&d.0.join("usb0/online"), "0\n");
        let (ac, pct, status) = power(&d.0);
        assert_eq!(ac, Value::Bool(true));
        assert_eq!(pct.as_deref(), Some("90"));
        assert_eq!(status, "Discharging");
    }

    #[test]
    fn kernel_runs_count_this_boot_and_the_unclean_ones() {
        let d = Scratch::new("boot-cause-runs");
        let rec = d.0.join("h.jsonl");
        write(
            &rec,
            r#"{"previous":{"shutdown":"unclean","kernel":"k1"}}
{"previous":{"shutdown":"clean","kernel":"k1"}}
{"previous":{"shutdown":"unclean","kernel":"k2"}}
"#,
        );
        let rec = rec.display().to_string();
        assert_eq!(kernel_runs(&rec, "k1"), "2 of 3");
        assert_eq!(kernel_runs("/nonexistent/x.jsonl", "k1"), "1 of 1");
    }

    #[test]
    fn a_record_line_keeps_the_jq_key_order_and_drops_empty_evidence() {
        let c = Cfg {
            host: "h".into(),
            dir: "/d".into(),
            state: PathBuf::new(),
            pstore: PathBuf::new(),
            power: PathBuf::new(),
            thermal: PathBuf::new(),
            hwmon: PathBuf::new(),
            boot_id: "b".into(),
        };
        let f = Found {
            cause: "previous-boot-not-in-journal",
            confidence: "none",
            shutdown: "unknown",
            last_epoch: 0,
            gap_s: 0,
            kernel: String::new(),
            evidence: Vec::new(),
            gaps: vec!["g".into()],
            sample: None,
            body: String::new(),
            co: None,
        };
        assert_eq!(
            record_line(&c, 5, Value::Num(4.0), &f),
            r#"{"host":"h","boot_id":"b","recorded_epoch":5,"boot_epoch":4,"previous":{"shutdown":"unknown","last_log_epoch":0,"gap_s":0,"kernel":null},"cause":"previous-boot-not-in-journal","confidence":"none","evidence":[],"gaps":["g"],"hosts_rebooted_with":null,"last_sample":null,"last_log":[""]}"#
        );
    }

    #[test]
    fn last_renders_a_record_in_utc() {
        let v = json::parse(
            r#"{"boot_epoch":1795000600,"cause":"silent-death","confidence":"low","previous":{"last_log_epoch":1795000000,"gap_s":600},"evidence":["e1"],"gaps":["g1"],"last_log":["x"]}"#,
        )
        .unwrap();
        let mut out = Vec::new();
        render(&v, &mut out).unwrap();
        assert_eq!(
            out,
            vec![
                "boot 2026-11-18 11:16:40 UTC: the boot before it ended silent-death (low)",
                "previous log stopped 2026-11-18 11:06:40 UTC, 600 s before this boot",
                "  evidence: e1",
                "  gap: g1",
                "  | x",
            ]
        );
        let v = json::parse(r#"{"boot_epoch":0,"cause":"c","confidence":"n","previous":{"last_log_epoch":0},"evidence":null}"#).unwrap();
        let mut out = Vec::new();
        assert!(render(&v, &mut out).is_err());
        assert_eq!(out.len(), 1);
    }
}
