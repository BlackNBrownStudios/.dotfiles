//! The load this machine's pace judges and the holds it raises (lib/pace.sh's load wrappers).
//!
//! Its `fleet-dispatch store` ops, each taking the flags of `load_read` (the caller's own settings, so
//! a shell's or a test's value is the one read):
//! load-why < record          why the load holds a start, or nothing
//! machine-why < record       fleet-assess's hold and load-why's, `; `-joined, or nothing
//! (`fleet-dispatch cpu-read`, a verb, not an op: the probe asks each machine for its busy cores and 15-min load)

use super::op::{text_out, Ops};
use super::pace::{cpu_jiffies, num, over_pace, started_epochs};
use crate::ask::sys::{run, Opt};
use fleet_base::call::{need, Call};
use fleet_base::clock;
use fleet_base::json;

/// The CPU busy reads only samples this old, in seconds. Under the low end one frame swings (a 2 s
/// top frame read 17-41% within one busy hour, ar-975); past the high end it is no longer now.
pub(crate) const CPU_SPAN_MIN: i64 = 30; // mechanism: a sample window's floor, not a wait
pub(crate) const CPU_SPAN_MAX: i64 = 300; // limit(fact): the oldest sample that still reads as now, and the age record.rs keeps to

const UNREAD: &str = "the chain record (notes log --days 2 --json) could not be read";

/// The CPUs the load reads, as a list ("2-11,18-27"): `allow`, else this process's
/// Cpus_allowed_list, the set nproc counts.
pub(crate) fn cpu_set(allow: &str) -> String {
    if !allow.is_empty() {
        return allow.to_string();
    }
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The cores busy between `jiffies` (`<busy> <total> <set>`, cpu_jiffies) and the newest line of
/// `samples` (`<epoch> <busy> <total> <set>`) over the same set and inside the span, and that line's
/// age; None with no such line or a total that did not grow. A delta between two sets (a pinned
/// timer's sample read from an unpinned shell) means nothing.
fn cpu_busy(samples: &str, jiffies: &str, now: i64, cores: f64) -> Option<(String, i64)> {
    let j: Vec<&str> = jiffies.split_whitespace().collect();
    let [busy, total, set] = j[..] else {
        return None;
    };
    let (ts, b, t) = samples
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let [ts, b, t, s] = f[..] else {
                return None;
            };
            let ts = ts.parse::<i64>().ok()?;
            let inside = (CPU_SPAN_MIN..=CPU_SPAN_MAX).contains(&(now - ts));
            (s == set && inside).then(|| (ts, num(b), num(t)))
        })
        .next_back()?;
    let total = num(total);
    (total > t).then(|| {
        let cores_busy = (num(busy) - b) / (total - t) * cores;
        (format!("{cores_busy:.1}"), now - ts)
    })
}

/// Whether the busy cores, not the 1-min load, are the load judged: they are the lower reading and the
/// 15-min load, when read, is within `limit15`. One rule for this machine's hold and for the room a
/// probe reads of every machine (place.rs), so a start is refused on neither's blocked threads alone.
pub(super) fn busy_is_judged(load1: f64, busy: f64, load15: Option<f64>, limit15: f64) -> bool {
    load15.is_some_and(|l| l <= limit15) && busy < load1
}

/// A probed machine's judged load, as `Reading::load` reads this one's: `busy` when it is judged
/// (busy_is_judged), else `load1`. Unread busy or 15-min load judge the 1-min load.
pub(super) fn judged_load(load1: &str, busy: &str, load15: &str, limit15: f64) -> String {
    let read = |s: &str| s.parse::<f64>().ok();
    match read(busy) {
        Some(b) if busy_is_judged(num(load1), b, read(load15), limit15) => busy.to_string(),
        _ => load1.to_string(),
    }
}

/// `<cores busy> <15-min load>` of this machine, `-` for one unread, for a probe's ask
/// (probe.rs), which reads them over ssh where no pass's samples are at hand. The cores are the CPUs
/// this process may run on, the set the samples (record.rs) are taken over.
fn cpu_read() -> String {
    let path = |name: &str, rel: &str| {
        agent_core::paths::env_path(name).unwrap_or_else(|| agent_core::session::home().join(rel))
    };
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let set = cpu_set(&fleet_base::env_set("DISPATCH_CPUS_ALLOWED").unwrap_or_default());
    let cores = super::hosts::cpuset_count(&set).map_or(1.0, |n| n as f64);
    let stat =
        fleet_base::env_set("DISPATCH_PROC_STAT").unwrap_or_else(|| "/proc/stat".to_string());
    let samples = read(path(
        "DISPATCH_CPU_SAMPLES",
        ".cache/fleet-dispatch/cpu-samples",
    ));
    let busy = cpu_jiffies(&read(stat.into()), &set)
        .and_then(|j| cpu_busy(&samples, &j, clock::now(), cores))
        .map_or("-".to_string(), |(b, _)| b);
    let load15 = read("/proc/loadavg".into())
        .split_whitespace()
        .nth(2)
        .unwrap_or("-")
        .to_string();
    format!("{busy} {load15}")
}

/// `fleet-dispatch cpu-read`, which the dispatching machine's probe asks each machine for (probe.rs).
pub fn cpu_read_verb(_: &[String]) -> i32 {
    println!("{}", cpu_read());
    0
}

/// The readings the pace judges: the 1-min and 15-min load averages, and the cores busy now with the
/// age of the sample they were read against.
pub(super) struct Reading {
    load1: Option<String>,
    load15: Option<String>,
    busy: Option<(String, i64)>,
    /// The 15-min load the pace allows: `--max` for each CPU the machine has, as NodeLoadHigh judges it.
    limit15: f64,
}

impl Reading {
    /// The busy cores, when they are the load judged: they are the lower reading and the 15-min load is
    /// within the pace.
    ///
    /// Why busy at all: load average lags a spike by minutes and counts threads blocked in the kernel,
    /// which use no CPU; on 2026-11-17 the 0.9 pace held 150+ runnable items for an hour with the CPU
    /// 66% idle (ar-2851). Why only while the 15-min load is within the pace: over it there is no spike,
    /// and starts admitted on the busy reading's dips between build bursts held razer-laptop over the
    /// alert line (ar-11107, 2026-12-22: 39 sessions started there in 80 min). A longer hold of blocked
    /// threads therefore holds this machine, where NodeLoadHigh reports it too, and the workers take the
    /// items. fleet-assess's HOLD still judges load average alone.
    fn busy_judged(&self) -> Option<&(String, i64)> {
        let busy = self.busy.as_ref()?;
        busy_is_judged(
            self.load1.as_deref().map_or(0.0, num),
            num(&busy.0),
            self.load15.as_deref().map(num),
            self.limit15,
        )
        .then_some(busy)
    }

    pub(super) fn load(&self) -> &str {
        match self.busy_judged() {
            Some((b, _)) => b,
            None => self.load1.as_deref().unwrap_or("0"),
        }
    }

    pub(super) fn busy(&self) -> &str {
        self.busy.as_ref().map_or("-", |(b, _)| b)
    }

    pub(super) fn load1(&self) -> &str {
        self.load1.as_deref().unwrap_or("-")
    }

    pub(super) fn load15(&self) -> &str {
        self.load15.as_deref().unwrap_or("-")
    }
}

pub(super) fn reading(c: &Call) -> Result<Reading, String> {
    let read = |flag| Ok::<_, String>(std::fs::read_to_string(need(c, flag)?).unwrap_or_default());
    let avg = read("--loadavg")?;
    let mut avg = avg.split_whitespace().map(str::to_string);
    let (load1, load15) = (avg.next(), avg.nth(1));
    let cores = num(need(c, "--cores")?);
    let samples = read("--samples")?;
    let busy = cpu_jiffies(&read("--proc-stat")?, &cpu_set(need(c, "--cpus")?))
        .and_then(|j| cpu_busy(&samples, &j, clock::now(), cores));
    let limit15 = num(need(c, "--max")?) * num(need(c, "--all-cpus")?);
    Ok(Reading {
        load1,
        load15,
        busy,
        limit15,
    })
}

/// The part of a start `age` seconds old that the load judged does not show yet, 1 to 0. The busy
/// reading (`span`, the seconds it averages) holds age/span of it; the 1-min load average decays by
/// e every 60 s, the kernel's own figure, so it lacks exp(-age/60).
///
/// A start holds one core for this part alone: the load is measured, and only what it cannot show
/// yet is reserved. One core: measured 2026-12-18, n=360 isolated starts, a start adds 0.79 busy
/// cores on a worker, p90 1.16 (ar-10428). Held whole for the settle window, a start the load
/// already shows is counted twice: 18 in 5 min is 18 cores on a 16-core machine (2026-12-28), and
/// starts stopped at 28 of 35 on an idle one (2026-12-01, ar-7228).
pub(crate) fn unseen(age: f64, span: Option<i64>) -> f64 {
    let age = age.max(0.0);
    match span {
        Some(span) if span > 0 => (1.0 - age / span as f64).max(0.0),
        _ => (-age / 60.0).exp(),
    }
}

/// The starts still to count and the cores they hold: those of `epochs` inside the window of `win`
/// seconds, each by its `unseen` part, plus `fresh`, the starts no event records yet, each whole.
fn pending(epochs: &[i64], now: i64, win: i64, decay: Option<i64>, fresh: i64) -> (i64, f64) {
    let (mut n, mut sum) = (0, 0.0);
    for e in epochs {
        let age = (now - e).max(0);
        if age > win {
            continue;
        }
        let w = unseen(age as f64, decay);
        if w > 0.0 {
            n += 1;
            sum += w;
        }
    }
    (n + fresh, sum + fresh as f64)
}

/// The value of `key` in one block of `systemctl show`, empty when the block has none.
pub(super) fn show_field<'a>(block: &'a str, key: &str) -> &'a str {
    block
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
}

/// The start epochs of the headless land units (lib/adopt.sh dispatch_land's `fleet-land-*`) in
/// `show` (`systemctl --user show 'fleet-land-*' -p Id,ActiveState,ActiveEnterTimestamp
/// --timestamp=unix`, blank-line-separated blocks): a unit active or still activating counts at its
/// start time, or before systemd has one at its `own` start, else `now`. Each `own` unit (a reap's
/// own starts, `--lands`) that `show` does not list yet counts at its start, so the bound never
/// waits on systemd's timing (ar-11873 /code-review high).
fn land_starts(show: &str, own: &[(String, i64)], now: i64) -> Vec<i64> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for block in show.split("\n\n") {
        let get = |k: &str| show_field(block, k);
        let (id, st) = (get("Id"), get("ActiveState"));
        if id.is_empty() || !matches!(st, "active" | "activating") {
            continue;
        }
        let mine = own.iter().find(|(u, _)| u == id).map(|(_, e)| *e);
        let at = get("ActiveEnterTimestamp")
            .trim_start_matches('@')
            .parse()
            .ok();
        out.push(at.or(mine).unwrap_or(now));
        seen.push(id.to_string());
    }
    out.extend(
        own.iter()
            .filter(|(u, _)| !seen.contains(u))
            .map(|(_, e)| *e),
    );
    out
}

/// The headless lands this machine runs, as start epochs (land_starts): systemd's list, and the
/// units `--lands` names (`<unit>=<epoch>` words, a reap's own starts: settle.sh LAND_STARTED). A
/// word that is not one is an error, never a land dropped from the count; a show that fails counts
/// the `--lands` starts alone.
fn land_epochs(c: &Call, now: i64) -> Result<Vec<i64>, String> {
    let own = c
        .flag("--lands")
        .unwrap_or_default()
        .split_whitespace()
        .map(|w| {
            w.split_once('=')
                .and_then(|(u, e)| Some((u.to_string(), e.parse().ok()?)))
                .ok_or_else(|| format!("{}: --lands {w} is not <unit>=<epoch>", c.op))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let show = run(
        &[
            "systemctl",
            "--user",
            "show",
            "fleet-land-*",
            "-p",
            "Id,ActiveState,ActiveEnterTimestamp",
            "--timestamp=unix",
        ],
        &Opt::quiet(),
    );
    let listed = if show.code == 0 {
        show.out.as_str()
    } else {
        ""
    };
    Ok(land_starts(listed, &own, now))
}

/// `pending` over the record on stdin and the headless lands (land_epochs), as `<starts>` and
/// `<cores>`; None when the record cannot be read, since the starts are then unknown, never 0, and
/// the load gate holds. A start's load arrives minutes late on the 1-min average, so a loop of
/// starts that each read the load sees the same low number; counting the starts closes that. A
/// headless land runs agent-land's overlay gate here and holds a core as a session start does, so
/// it is counted the same way: any number start while the load has room, none past it (ar-11873).
pub(super) fn pending_load(
    c: &Call,
    r: &Reading,
    record: Option<&str>,
) -> Result<Option<(i64, String)>, String> {
    let win = super::op::int(c, "--settle-min")? * 60;
    let fresh = super::op::int(c, "--fresh")?;
    let Some(Ok(rows)) = record.map(|t| json::slurp(t, "pending-load record")) else {
        return Ok(None);
    };
    let now = clock::now();
    let mut epochs = started_epochs(&rows, now, now - win);
    epochs.extend(land_epochs(c, now)?);
    let decay = r.busy_judged().map(|(_, span)| *span);
    let (n, sum) = pending(&epochs, now, win, decay, fresh);
    Ok(Some((n, format!("{sum:.1}"))))
}

/// Why the load holds a start, or nothing. Every start reads it: no floor goes past it (plan
/// floors-obey-load P1, the human 2026-12-08: only load and the weekly pace cap a start).
fn load_why(c: &Call, record: Option<&str>) -> Result<Option<String>, String> {
    let r = reading(c)?;
    let (cores, max) = (need(c, "--cores")?, need(c, "--max")?);
    let settle = need(c, "--settle-min")?;
    Ok(load_hold(
        &r,
        cores,
        max,
        settle,
        pending_load(c, &r, record)?,
    ))
}

/// load_why's hold over a reading and its pending starts (pending_load's answer, None unread).
fn load_hold(
    r: &Reading,
    cores: &str,
    max: &str,
    settle: &str,
    pending: Option<(i64, String)>,
) -> Option<String> {
    // Unknown starts hold the start (fail closed): read as none, a pass started into a load its starts
    // had not shown yet.
    let Some((starts, pend)) = pending else {
        return Some(format!(
            "load unknown: {UNREAD}, so the starts of the last {settle} min cannot be counted against the {max} pace"
        ));
    };
    let load = r.load();
    if !over_pace(load, cores, &pend, max) {
        return None;
    }
    let lower = match r.busy.as_ref() {
        Some((busy, _)) => format!(
            " (1-min load {}, 15-min {}, {busy} cores busy; the pace reads the lower while the 15-min load is within it)",
            r.load1(),
            r.load15()
        ),
        None => String::new(),
    };
    let plus = if starts == 0 {
        String::new()
    } else {
        format!(
            " plus {pend} it does not show yet of the {starts} started in the last {settle} min"
        )
    };
    Some(format!(
        "load {load}{lower}{plus} on {cores} cores is over the {max} pace"
    ))
}

/// fleet-assess's hold on this machine (load, memory, stall, temperature, a local load hold). A
/// critical Tctl (cpu-temp.sh FLEET_CRIT_TCTL), which the verdict names ahead of every other reason,
/// is named in the hold (tuf-b550 powered off at 110 C, 2026-11-25, ar-6357).
fn assess_why(code: i32, verdict: &str) -> Option<String> {
    if code == 0 {
        return None;
    }
    let v = verdict.trim_end_matches('\n');
    let critical = v
        .strip_prefix("HOLD tctl ")
        .is_some_and(|rest| rest.contains(" critical"));
    let said = if critical {
        v.split(" (").next().unwrap_or(v)
    } else {
        "HOLD"
    };
    Some(format!("fleet-assess says {said}"))
}

/// The record on stdin with `--record ok`, None (unread) with any other word.
fn record(c: &Call) -> Result<Option<String>, String> {
    (need(c, "--record")? == "ok")
        .then(|| c.stdin_text())
        .transpose()
}

/// fleet-assess's hold and load_why's over `record` (the chain record, None unread), `; `-joined.
pub(super) fn machine_why(c: &Call, record: Option<&str>) -> Result<String, String> {
    let r = run(&["fleet-assess", "--watch-probe"], &Opt::quiet());
    let whys = [assess_why(r.code, &r.out), load_why(c, record)?];
    Ok(whys.into_iter().flatten().collect::<Vec<_>>().join("; "))
}

pub(super) const FLAGS: &[&str] = &[
    "--cores",
    "--record",
    "--max",
    "--settle-min",
    "--fresh",
    "--lands",
    "--loadavg",
    "--proc-stat",
    "--cpus",
    "--all-cpus",
    "--samples",
];

pub(crate) const OPS: &Ops = &[
    ("load-why", FLAGS, 0, |c| {
        Ok(text_out(
            &load_why(c, record(c)?.as_deref())?.unwrap_or_default(),
        ))
    }),
    ("machine-why", FLAGS, 0, |c| {
        Ok(text_out(&machine_why(c, record(c)?.as_deref())?))
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probed_load_is_the_cores_busy_when_they_are_the_lower_reading_in_a_spike() {
        // 2026-12-30: load 23.35 on 20 cores with 32% busy; the pace allows 1.2 * 20 = 24 of load 15.
        assert_eq!(judged_load("23.35", "6.4", "5.0", 24.0), "6.4");
        // NEGATIVE CONTROL: busy over the load, a 15-min load over the pace, or no reading.
        assert_eq!(judged_load("3.0", "6.4", "5.0", 24.0), "3.0");
        assert_eq!(judged_load("23.35", "6.4", "30.0", 24.0), "23.35");
        assert_eq!(judged_load("23.35", "-", "5.0", 24.0), "23.35");
        assert_eq!(judged_load("23.35", "6.4", "-", 24.0), "23.35");
    }

    #[test]
    fn the_cpu_busy_reads_the_newest_sample_of_its_own_set_inside_the_span() {
        let samples = "900 0 0 2-3\n950 10 100 2-3\n960 99 99 0-1\n990 50 500 2-3\n";
        // at 1000 only the 950 line is over 30 s old among the 2-3 ones that follow 900
        assert_eq!(
            cpu_busy(samples, "60 200 2-3", 1000, 4.0),
            Some(("2.0".to_string(), 50))
        );
        // NEGATIVE CONTROL: another set, a total that did not grow, every line too old, no reading
        assert_eq!(cpu_busy(samples, "60 200 4-5", 1000, 4.0), None);
        assert_eq!(cpu_busy(samples, "60 100 2-3", 1000, 4.0), None);
        assert_eq!(cpu_busy(samples, "60 200 2-3", 2000, 4.0), None);
        assert_eq!(cpu_busy(samples, "", 1000, 4.0), None);
        // a line written before samples named their CPU set is no reading of any set
        assert_eq!(cpu_busy("950 10 100\n", "60 200 2-3", 1000, 4.0), None);
    }

    #[test]
    fn the_cpu_set_is_the_one_given_else_this_process_s_allowed_list() {
        assert_eq!(cpu_set("2-3"), "2-3");
        let own = std::fs::read_to_string("/proc/self/status").unwrap();
        let allowed = own
            .lines()
            .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
            .unwrap()
            .trim();
        // NEGATIVE CONTROL: none given is never empty, it is the set nproc counts
        assert!(!allowed.is_empty());
        assert_eq!(cpu_set(""), allowed);
    }

    #[test]
    fn the_pace_reads_the_busy_cores_when_lower_and_the_15_min_load_is_within_it() {
        let read = |load1: Option<&str>, load15: Option<&str>, busy: Option<&str>| {
            Reading {
                load1: load1.map(str::to_string),
                load15: load15.map(str::to_string),
                busy: busy.map(|b| (b.to_string(), 60)),
                limit15: 0.9 * 16.0,
            }
            .load()
            .to_string()
        };
        assert_eq!(read(Some("18"), Some("14.4"), Some("2.0")), "2.0");
        // the 15-min load over the pace, or unread, is no spike: the 1-min load is judged
        assert_eq!(read(Some("18"), Some("14.5"), Some("2.0")), "18");
        assert_eq!(read(Some("18"), None, Some("2.0")), "18");
        // NEGATIVE CONTROL: busy at or over the 1-min load, or unread, is never the reading
        assert_eq!(read(Some("8"), Some("8"), Some("9")), "8");
        assert_eq!(read(Some("8"), Some("8"), Some("8")), "8");
        assert_eq!(read(Some("8"), Some("8"), None), "8");
        assert_eq!(read(None, None, Some("2.0")), "0");
    }

    #[test]
    fn a_start_counts_only_for_the_part_the_judged_reading_does_not_show() {
        // the 1-min load average: whole when new, about a third at a minute, nothing by five
        assert_eq!(unseen(0.0, None), 1.0);
        assert!((unseen(60.0, None) - 0.368).abs() < 0.001);
        assert!(unseen(300.0, None) < 0.01);
        // 18 starts spread over 5 minutes hold under 4 cores, never 18
        let spread: Vec<i64> = (0..18).map(|i| 1000 - i * 300 / 18).collect();
        let (n, held) = pending(&spread, 1000, 300, None, 0);
        assert_eq!(n, 18);
        assert!(held < 4.5, "{held}");
        // NEGATIVE CONTROL: a burst the load cannot show yet holds a core each (ar-875: 21 hand
        // starts read one stale load and took 24 cores from 14.6 to 73.6)
        assert_eq!(pending(&[1000; 21], 1000, 300, None, 0), (21, 21.0));
        assert!(over_pace("0.1", "24", "21.0", "0.7"));
        // out of the window counts nothing
        assert_eq!(pending(&[100], 1000, 600, None, 0), (0, 0.0));
        assert_eq!(pending(&[1000, 970], 1000, 600, Some(60), 0), (2, 1.5));
        // a start older than the span is all in the reading; fresh picks count whole
        assert_eq!(pending(&[900], 1000, 600, Some(60), 2), (2, 2.0));
        // an event stamped ahead of now is no older than now
        assert_eq!(pending(&[1100], 1000, 600, Some(60), 0), (1, 1.0));
    }

    #[test]
    fn a_land_unit_active_or_activating_counts_and_so_does_a_reap_start_systemd_does_not_list() {
        let show = "Id=fleet-land-a.service\nActiveState=active\nActiveEnterTimestamp=@100\n\n\
                    Id=fleet-land-b.service\nActiveState=inactive\nActiveEnterTimestamp=@200\n\n\
                    Id=fleet-land-c.service\nActiveState=activating\nActiveEnterTimestamp=\n";
        let own = |v: &[(&str, i64)]| {
            v.iter()
                .map(|(u, e)| (u.to_string(), *e))
                .collect::<Vec<_>>()
        };
        let mine = own(&[("fleet-land-c.service", 150), ("fleet-land-d.service", 160)]);
        assert_eq!(land_starts(show, &mine, 999), vec![100, 150, 160]);
        // an activating unit no reap here started counts from now
        assert_eq!(land_starts(show, &[], 999), vec![100, 999]);
        // three lands started this second each hold a core, as three session starts do
        assert_eq!(pending(&[1000; 3], 1000, 600, None, 0), (3, 3.0));
        // NEGATIVE CONTROL: an inactive unit, or nothing listed, counts only the reap's own starts
        assert_eq!(land_starts("", &[], 999), Vec::<i64>::new());
        assert_eq!(
            land_starts("", &own(&[("fleet-land-d.service", 160)]), 999),
            vec![160]
        );
        let call = |a: &[&str]| {
            Call::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap()
        };
        assert!(land_epochs(&call(&["load-why", "--lands", "fleet-land-d.service"]), 0).is_err());
    }

    #[test]
    fn a_fleet_assess_refusal_holds_and_names_a_critical_temperature() {
        assert_eq!(assess_why(0, "GO"), None);
        assert_eq!(
            assess_why(1, "HOLD load 40\n").as_deref(),
            Some("fleet-assess says HOLD")
        );
        assert_eq!(
            assess_why(1, "HOLD tctl 96C critical (max 95C)\n").as_deref(),
            Some("fleet-assess says HOLD tctl 96C critical")
        );
        // NEGATIVE CONTROL: a tctl line that is not critical names no temperature
        assert_eq!(
            assess_why(1, "HOLD tctl 80C (x)").as_deref(),
            Some("fleet-assess says HOLD")
        );
    }

    // fleet_dispatch_headroom.bats "headroom counts a session just started against the load room by
    // the part the 1-min load does not show yet" (ar-11951): starts now, 4 and 30 min ago, a 5-min window.
    #[test]
    fn a_session_just_started_holds_the_part_the_1_min_load_does_not_show_yet() {
        let now = clock::epoch("2026-12-20T10:30:00Z").unwrap();
        let rows = json::values(
            r#"{"stage":"dispatch","action":"started","ts":"2026-12-20T10:30:00Z"}
{"stage":"dispatch","action":"started","ts":"2026-12-20T10:26:00Z"}
{"stage":"dispatch","action":"started","ts":"2026-12-20T10:00:00Z"}"#,
        );
        let epochs = started_epochs(&rows, now, now - 300);
        let (n, held) = pending(&epochs, now, 300, None, 0);
        // two in the window: the new one holds about a core, the 4-min one about nothing
        assert_eq!(n, 2);
        assert!((0.7..=1.1).contains(&held), "{held}");
        // NEGATIVE CONTROL: the 30-min start is outside the window, and counts nothing on its own
        assert_eq!(pending(&[now - 1800], now, 300, None, 0), (0, 0.0));
    }

    // The load hold's text, as the bats cases "headroom is 0 and names what holds" and "a loop of
    // hand starts is held ..." read it through `fleet-dispatch headroom` (ar-11951).
    #[test]
    fn the_load_hold_names_the_reading_the_unseen_starts_and_the_pace() {
        let read = |load1: &str, load15: &str, busy: Option<&str>| Reading {
            load1: Some(load1.into()),
            load15: Some(load15.into()),
            busy: busy.map(|b| (b.to_string(), 60)),
            limit15: 0.9 * 16.0,
        };
        let none = || Some((0, "0.0".to_string()));
        assert_eq!(
            load_hold(&read("99.0", "99.0", None), "40", "0.7", "5", none()).as_deref(),
            Some("load 99.0 on 40 cores is over the 0.7 pace")
        );
        // a tenth of a core under the pace: open, and one start the load does not show yet fills it
        assert_eq!(
            load_hold(&read("27.90", "27.90", None), "40", "0.7", "5", none()),
            None
        );
        assert_eq!(
            load_hold(
                &read("27.90", "27.90", None),
                "40",
                "0.7",
                "5",
                Some((1, "1.0".into()))
            )
            .as_deref(),
            Some("load 27.90 plus 1.0 it does not show yet of the 1 started in the last 5 min on 40 cores is over the 0.7 pace")
        );
        // the busy cores judged in place of the 1-min load are named beside it
        assert_eq!(
            load_hold(&read("18", "14.4", Some("12.0")), "16", "0.7", "5", none()).as_deref(),
            Some("load 12.0 (1-min load 18, 15-min 14.4, 12.0 cores busy; the pace reads the lower while the 15-min load is within it) on 16 cores is over the 0.7 pace")
        );
        // unread starts hold (fail closed), whatever the load
        assert_eq!(
            load_hold(&read("0.1", "0.1", None), "40", "0.7", "5", None).unwrap(),
            format!("load unknown: {UNREAD}, so the starts of the last 5 min cannot be counted against the 0.7 pace")
        );
        // NEGATIVE CONTROL: a load under the pace holds nothing
        assert_eq!(
            load_hold(&read("0.10", "0.10", None), "40", "0.7", "5", none()),
            None
        );
    }
}
