//! The cores the fleet lease's holder needs: what the lease's singletons used in their busiest 15 minutes,
//! read from this machine's user journal, and the largest such peak any machine published.

use super::{digits, go, md_hm, Ctx};
use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// The seconds in one CPU bucket.
// mechanism: a quarter hour, the span the holder size is measured over
const BUCKET: f64 = 900.0;

/// What a lease's singletons used here: the busiest bucket, the window's total, and each unit's share.
pub(crate) struct LeaseCpu {
    pub peak: u64,
    pub at: i64,
    pub total: u64,
    /// (CPU-s in the peak, CPU-s in the window, unit), most first.
    pub units: Vec<(u64, u64, String)>,
}

/// The lease's holder size: cores, the peak that sized it, where and from when.
pub(crate) struct Need {
    pub cores: u64,
    pub peak: u64,
    pub host: String,
    pub at: i64,
}

fn window_s() -> Option<u64> {
    digits(&fleet_base::var_or("FLEET_SIZE_WINDOW_S", "86400")).filter(|w| *w > 0)
}

fn margin() -> Option<f64> {
    let m = fleet_base::var_or("FLEET_READY_CPU_MARGIN", "2");
    let (a, b) = m
        .split_once('.')
        .map_or((m.as_str(), None), |(a, b)| (a, Some(b)));
    let shaped = digits(a).is_some() && b.is_none_or(|b| digits(b).is_some());
    shaped.then(|| m.parse().ok()).flatten()
}

fn margin_text() -> String {
    fleet_base::var_or("FLEET_READY_CPU_MARGIN", "2")
}

/// The user journal's "Consumed ... CPU time" lines since `since`, then one line of the same form for each
/// listed unit running now (its CPUUsageNSec since it left inactive): a persistent unit logs Consumed only when
/// it stops, and Sentinel runs for days. A oneshot that exited but stays active logs its line when it stops, so
/// it is left to that line. A unit with CPU accounting off reads [not set], or on an older systemd 2^64-1,
/// which is no count and is skipped. FLEET_NODE_ULOG names a file that stands in for both (tests).
fn ulog(since: i64, units: &[String]) -> String {
    if let Some(f) = fleet_base::env_set("FLEET_NODE_ULOG") {
        return std::fs::read_to_string(f).unwrap_or_default();
    }
    let mut out = journal_runs(since);
    if units.is_empty() {
        return out;
    }
    live_runs(units, &mut out);
    out
}

/// The closed runs: systemd's own `Consumed ... CPU time` journal lines since `since`.
fn journal_runs(since: i64) -> String {
    let at = format!("@{since}");
    let mut w: Vec<&str> = "journalctl --user -q --no-pager -o short-unix --since"
        .split(' ')
        .collect();
    w.extend([at.as_str(), "SYSLOG_IDENTIFIER=systemd"]);
    let j = go(&w, 60, false, &[]);
    j.out
        .lines()
        .filter(|l| l.contains(" CPU time"))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// A run still going, as a `Consumed` line of its own so it counts like a closed one.
fn live_runs(units: &[String], out: &mut String) {
    let mut w: Vec<&str> = "systemctl --user show -p Id -p ActiveState -p SubState -p CPUUsageNSec -p InactiveExitTimestamp --timestamp=unix"
        .split(' ')
        .collect();
    w.extend(units.iter().map(String::as_str));
    let s = go(&w, 30, false, &[]);
    let now = fleet_base::clock::now();
    let mut live = |m: &HashMap<&str, &str>| {
        let g = |k: &str| m.get(k).copied().unwrap_or("");
        let ns = g("CPUUsageNSec");
        let t = g("InactiveExitTimestamp")
            .trim_start_matches('@')
            .parse::<f64>()
            .unwrap_or(0.0) as i64;
        let on = matches!(
            g("ActiveState"),
            "active" | "activating" | "deactivating" | "reloading"
        );
        if !g("Id").is_empty()
            && on
            && g("SubState") != "exited"
            && digits(ns).is_some()
            && ns != "18446744073709551615"
            && t > 0
            && now > t
        {
            let secs = ns.parse::<f64>().unwrap_or(0.0) / 1e9;
            out.push_str(&format!("{now} live systemd[0]: {}: Consumed {secs:.3}s CPU time over {}s wall clock time\n", g("Id"), now - t));
        }
    };
    let mut block: HashMap<&str, &str> = HashMap::new();
    for l in s.out.lines() {
        if l.is_empty() {
            live(&block);
            block.clear();
        } else if let Some((k, v)) = l.split_once('=') {
            block.insert(k, v);
        }
    }
    live(&block);
}

/// systemd's span text ("1h 5min 3.2s", "850ms") in seconds.
fn span_secs(s: &str) -> f64 {
    s.split_whitespace()
        .map(|t| {
            let cut = t
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(t.len());
            let v: f64 = t[..cut].parse().unwrap_or(0.0);
            match &t[cut..] {
                "s" => v,
                "ms" => v / 1000.0,
                "min" => v * 60.0,
                "h" => v * 3600.0,
                "d" => v * 86400.0,
                "w" => v * 604_800.0,
                _ => 0.0,
            }
        })
        .sum()
}

/// One journal line of a wanted unit's `Consumed` report: (line time, unit, CPU seconds, wall seconds).
fn consumed(l: &str, want: &[String]) -> Option<(f64, String, f64, f64)> {
    let end = l
        .split_whitespace()
        .next()
        .and_then(|w| w.parse::<f64>().ok())
        .unwrap_or(0.0);
    // drop "<time> <host> <ident>: "
    let mut rest = l;
    for _ in 0..2 {
        rest = rest.split_once(' ').map_or("", |x| x.1);
    }
    let (_, rest) = rest.split_once(": ")?;
    let i = rest.find(": Consumed ")?;
    let u = &rest[..i];
    if !want.iter().any(|w| w == u) || !rest.contains(" CPU time") {
        return None;
    }
    let c = &rest[rest
        .rfind(": Consumed ")
        .map_or(0, |j| j + ": Consumed ".len())..];
    let cpu = span_secs(c.split(" CPU time").next().unwrap_or(""));
    let w = c
        .split_once(" CPU time over ")
        .and_then(|(_, r)| r.split_once(" wall clock"))
        .map_or(0.0, |(w, _)| span_secs(w));
    Some((end, u.to_string(), cpu, w))
}

/// The listed units' Consumed lines in 15-minute buckets: each run's CPU spread evenly over its wall time;
/// a bucket that starts before `since` is dropped.
fn buckets(want: &[String], log: &str, since: i64) -> LeaseCpu {
    let since = since as f64;
    let mut b: HashMap<i64, f64> = HashMap::new();
    let mut bu: HashMap<(i64, String), f64> = HashMap::new();
    let mut win: HashMap<String, f64> = HashMap::new();
    let mut total = 0.0;
    let mut add = |k: i64, u: &str, c: f64| {
        if (k as f64) * BUCKET < since {
            return;
        }
        *b.entry(k).or_default() += c;
        *bu.entry((k, u.to_string())).or_default() += c;
        *win.entry(u.to_string()).or_default() += c;
        total += c;
    };
    for l in log.lines() {
        let Some((end, u, cpu, w)) = consumed(l, want) else {
            continue;
        };
        if cpu <= 0.0 {
            continue;
        }
        if w < 1.0 {
            add((end / BUCKET) as i64, &u, cpu);
            continue;
        }
        let start = end - w;
        let mut k = (start / BUCKET) as i64;
        if (k as f64) * BUCKET < since {
            k = (since / BUCKET) as i64;
        }
        while k <= (end / BUCKET) as i64 {
            let lo = (k as f64 * BUCKET).max(start);
            let hi = ((k + 1) as f64 * BUCKET).min(end);
            if hi > lo {
                add(k, &u, cpu * (hi - lo) / w);
            }
            k += 1;
        }
    }
    peak_of(&b, &bu, &win, total)
}

/// The busiest bucket, and each unit's CPU in it and over the window, most window CPU first.
fn peak_of(
    b: &HashMap<i64, f64>,
    bu: &HashMap<(i64, String), f64>,
    win: &HashMap<String, f64>,
    total: f64,
) -> LeaseCpu {
    let mut pk: Option<i64> = None;
    let mut m = 0.0;
    let mut ks: Vec<_> = b.keys().copied().collect();
    ks.sort_unstable();
    for k in ks {
        if b[&k] > m {
            m = b[&k];
            pk = Some(k);
        }
    }
    let mut units: Vec<(u64, u64, String)> = win
        .iter()
        .map(|(u, w)| {
            let p = pk.map_or(0.0, |k| bu.get(&(k, u.clone())).copied().unwrap_or(0.0));
            (
                p.round_ties_even() as u64,
                w.round_ties_even() as u64,
                u.clone(),
            )
        })
        .collect();
    // sort -k3,3nr: window CPU-s, most first; ties by the whole line
    units.sort_by(|a, b| {
        b.1.cmp(&a.1).then_with(|| {
            format!("unit {} {} {}", a.0, a.1, a.2).cmp(&format!("unit {} {} {}", b.0, b.1, b.2))
        })
    });
    LeaseCpu {
        peak: m.round_ties_even() as u64,
        at: pk.map_or(0, |k| k * 900),
        total: total.round_ties_even() as u64,
        units,
    }
}

/// The lease's singletons (fleet-lease singletons) over the last FLEET_SIZE_WINDOW_S of this machine's user
/// journal. Err(code, message): 1 when fleet-lease lists none, 2 for a window that is no number.
pub(crate) fn lease_cpu(c: &Ctx, lease: &str) -> Result<LeaseCpu, (i32, String)> {
    let Some(win) = window_s() else {
        return Err((
            2,
            format!(
                "fleet-node: FLEET_SIZE_WINDOW_S is '{}', not a number of seconds",
                fleet_base::var_or("FLEET_SIZE_WINDOW_S", "86400")
            ),
        ));
    };
    let r = go(&[&c.lease, "singletons", "--lease", lease], 0, false, &[]);
    let units: Vec<String> = r.out.split_whitespace().map(String::from).collect();
    if r.code != 0 || units.is_empty() {
        return Err((
            1,
            format!("fleet-node: fleet-lease singletons --lease {lease} lists no units"),
        ));
    }
    let since = fleet_base::clock::now() - win as i64;
    let log = ulog(since, &units);
    Ok(buckets(&units, &log, since))
}

/// The lease-ready records, `(file name, parsed)`, dotfiles skipped as the shell glob did.
fn records() -> Vec<(String, Value)> {
    let Ok(dir) = agent_core::store::dir("lease-ready") else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(String, Value)> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let t = std::fs::read_to_string(e.path()).ok()?;
            Some((name, json::parse(&t)?))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The record of one host, or nothing.
pub(crate) fn record(host: &str) -> Option<Value> {
    records().into_iter().find(|r| r.0 == host).map(|r| r.1)
}

/// The cores the lease's holder needs, from the largest 15-minute peak any machine published for it in
/// FLEET_SIZE_WINDOW_S, or `extra` (peak, bucket start, host) when larger. Only the holder runs the
/// singletons, so its peak is the largest. None when none was measured: unknown is never a need. Err on a
/// margin that is no number.
pub(crate) fn holder_need(
    lease: &str,
    extra: Option<(u64, i64, &str)>,
) -> Result<Option<Need>, ()> {
    let m = margin().ok_or(())?;
    let since = fleet_base::clock::now() - window_s().unwrap_or(86400) as i64;
    let mut rows: Vec<(f64, String, Need)> = Vec::new();
    let mut push = |peak: f64, at: i64, host: String| {
        let line = format!("{peak} {at} {host}");
        rows.push((
            peak,
            line,
            Need {
                cores: 0,
                peak: peak as u64,
                host,
                at,
            },
        ));
    };
    for (_, r) in records() {
        if r.at("at").as_f64().unwrap_or(0.0) < since as f64 {
            continue;
        }
        let c = r.at("lease_cpu").at(lease);
        let peak = c.at("peak_cpu_s").as_f64().unwrap_or(0.0);
        if peak > 0.0 {
            let host = r
                .at("host")
                .as_str()
                .map_or_else(|| "?".to_string(), String::from);
            push(peak, c.at("peak_at").as_f64().unwrap_or(0.0) as i64, host);
        }
    }
    if let Some((p, at, host)) = extra {
        push(p as f64, at, host.to_string());
    }
    rows.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    let Some((peak, _, mut n)) = rows.pop() else {
        return Ok(None);
    };
    if peak <= 0.0 {
        return Ok(None);
    }
    let c = peak / BUCKET * m;
    n.cores = if c == c.floor() {
        c as u64
    } else {
        c as u64 + 1
    };
    Ok(Some(n))
}

/// This machine's cores as its agent units get them, the one count publish, ready and size read (ar-10645):
/// the kernel cpuset (EffectiveCPUs) of app-agentctl.slice, where the lanes and the lease's singletons run;
/// with that slice not running, its AllowedCPUs (home-config agent-host-budget's 50-agent-cpus.conf) where the
/// user manager has the cpuset controller; else every CPU. AllowedCPUs alone is recorded even where nothing is
/// pinned (razer-laptop, 2026-11-18, fleet-assess). nproc alone counts the caller's own cpuset, the cap inside
/// the publish unit and every CPU in a login shell, so ctl-hel1 published 2 while a hand ready said 4. Err(1)
/// with no CPU count at all (macOS), Err(2) when no user manager answers (no user bus over ssh): the count is
/// unknown, never every CPU in its place. FLEET_NODE_USER_CGROUP moves the user manager's cgroup directory (tests).
pub(crate) fn home_cores() -> Result<u64, i32> {
    let all = go(&["nproc", "--all"], 0, false, &[]);
    let all = if all.code == 0 {
        digits(all.out.trim())
    } else {
        None
    }
    .ok_or(1)?;
    let w: Vec<&str> = "systemctl --user show -p EffectiveCPUs -p AllowedCPUs app-agentctl.slice"
        .split(' ')
        .collect();
    let show = go(&w, 10, false, &[]);
    if show.code != 0 {
        return Err(2);
    }
    let get = |k: &str| {
        show.out
            .lines()
            .find_map(|l| l.strip_prefix(k))
            .unwrap_or("")
            .to_string()
    };
    let (eff, alw) = (get("EffectiveCPUs="), get("AllowedCPUs="));
    let uid = super::uid();
    let cg = fleet_base::var_or(
        "FLEET_NODE_USER_CGROUP",
        &format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service"),
    );
    let set = if !eff.is_empty() {
        eff
    } else if !alw.is_empty()
        && std::fs::read_to_string(format!("{cg}/cgroup.controllers"))
            .is_ok_and(|t| t.split_whitespace().any(|w| w == "cpuset"))
    {
        alw
    } else {
        return Ok(all);
    };
    let n = cpuset_len(&set).ok_or(2)?;
    Ok(if n > 0 && n < all { n } else { all })
}

/// How many CPUs a cpu list such as 2-3 or 2-11 18-27 names, None when it is not shaped like one.
fn cpuset_len(set: &str) -> Option<u64> {
    let shaped = set.starts_with(|c: char| c.is_ascii_digit())
        && set
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ',' | ' ' | '-'));
    shaped.then(|| {
        set.split([',', ' '])
            .filter(|t| !t.is_empty())
            .map(|t| match t.split_once('-') {
                None => 1,
                Some((a, b)) => {
                    b.parse::<u64>()
                        .unwrap_or(0)
                        .saturating_sub(a.parse::<u64>().unwrap_or(0))
                        + 1
                }
            })
            .sum()
    })
}

/// What a caller says when home_cores gives Err(2).
pub(crate) const HOME_CORES_UNKNOWN: &str =
    "no user manager answers systemctl --user, so the cores the agent units get are unknown here";

/// A line when this machine has fewer cores than the fleet lease's holder needs (holder_need): a home under
/// it runs the lease's singletons flat out at their busiest quarter hour, Sentinel among them.
pub(crate) fn cpu_needs(_c: &Ctx) -> Vec<String> {
    let Ok(hn) = holder_need("fleet", None) else {
        return vec![format!(
            "FLEET_READY_CPU_MARGIN is '{}', not a number",
            margin_text()
        )];
    };
    let Some(n) = hn else { return Vec::new() };
    let have = match home_cores() {
        Ok(h) => h,
        Err(2) => {
            eprintln!("fleet-node: {HOME_CORES_UNKNOWN}, so the core need is unchecked");
            return Vec::new();
        }
        Err(_) => return Vec::new(),
    };
    if have >= n.cores {
        return Vec::new();
    }
    vec![format!(
        "this machine has {have} cores and the fleet lease holder needs {}: its singletons used {} CPU-s in the 15 min from {} on {}, {:.1} cores busy, times FLEET_READY_CPU_MARGIN ({}); fleet-node size lists them by unit",
        n.cores, n.peak, md_hm(n.at), n.host, n.peak as f64 / BUCKET, margin_text()
    )]
}

/// Per lease: what its singletons used here (this machine's journal), unit by unit, then the holder size
/// holder_need gives from every machine's published measure and this one, and for the fleet lease each home's
/// cores (fleet-lease homes) beside it.
pub(crate) fn holder_size(c: &Ctx) -> i32 {
    if holder_need("fleet", None).is_err() {
        eprintln!(
            "fleet-node: FLEET_READY_CPU_MARGIN is '{}', not a number",
            margin_text()
        );
        return 2;
    }
    for lease in fleet_base::var_or("FLEET_LEASE_NAMES", "fleet tools").split_whitespace() {
        let (mut peak, mut at) = (0u64, 0i64);
        match lease_cpu(c, lease) {
            Ok(m) => {
                (peak, at) = (m.peak, m.at);
                print_lease_cpu(c, lease, &m);
            }
            Err((_, msg)) => eprintln!("{msg}"),
        }
        let Some(n) = holder_need(lease, Some((peak, at, &c.me))).ok().flatten() else {
            println!("{lease} lease holder: no machine has measured its singletons yet (fleet-node publish on the holder)");
            continue;
        };
        println!(
            "{lease} lease holder: {} cores ({} CPU-s in the busiest 15 min, on {} from {}, {:.1} cores busy, times FLEET_READY_CPU_MARGIN {})",
            n.cores, n.peak, n.host, md_hm(n.at), n.peak as f64 / BUCKET, margin_text()
        );
        if lease != "fleet" || agent_core::store::dir("lease-ready").is_err() {
            continue;
        }
        for h in super::needs::lease_homes(c) {
            println!("{}", home_line(c, &h, n.cores));
        }
    }
    0
}

/// One lease's measured CPU here, and its units' share of the peak.
fn print_lease_cpu(c: &Ctx, lease: &str, m: &LeaseCpu) {
    let h = window_s().unwrap_or(86400) / 3600;
    let avg = if h == 0 {
        0.0
    } else {
        m.total as f64 / (h * 3600) as f64
    };
    let mut s = format!(
        "{lease} lease, measured on {} over {h} h: {} CPU-s, {avg:.1} cores on average",
        c.me, m.total
    );
    if m.peak > 0 {
        s.push_str(&format!(
            "; the busiest 15 min from {} used {} CPU-s, {:.1} cores busy",
            if m.at == 0 {
                String::new()
            } else {
                md_hm(m.at)
            },
            m.peak,
            m.peak as f64 / BUCKET
        ));
    }
    println!("{s}\n  {:>10} {:>12}  unit", "CPU-s", "in the peak");
    for (inpeak, w, u) in &m.units {
        println!("  {w:>10} {inpeak:>12}  {u}");
    }
}

/// One home's line under the fleet lease: its cores against what the holder's peak needs.
fn home_line(c: &Ctx, h: &str, need: u64) -> String {
    let p: Result<u64, &str> = if h == c.me {
        match home_cores() {
            Ok(p) => Ok(p),
            Err(2) => Err("unknown"),
            Err(_) => Ok(0),
        }
    } else {
        Ok(record(h)
            .and_then(|r| r.at("cores").as_f64())
            .unwrap_or(0.0) as u64)
    };
    match p {
        Err(_) => format!("  {h}: {HOME_CORES_UNKNOWN}"),
        Ok(0) => format!("  {h}: has published no core count (fleet-node publish there)"),
        Ok(p) if p < need => format!("  {h}: {p} cores, under it: not ready to hold the lease"),
        Ok(p) => format!("  {h}: {p} cores"),
    }
}
