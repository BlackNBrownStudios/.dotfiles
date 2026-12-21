//! The lease holder's pass health: how its last `fleet-dispatch run` pass ended, read from
//! `pass-steps.jsonl` in the synced dispatch store (`pass_steps_record`, fleet-dispatch
//! `docs/contract.md`). Only the lease holder runs a pass, so the newest line is the holder's, and
//! the file syncs with the store, so every machine reads the same pass. The verdict draws it on the
//! dispatch node (`queue_verdict`) and the Dispatch now panel shows it (`dispatch_now`). Why: the
//! holder's own logs are local, and ctl-hel1's passes stopped at the unit's 30 minutes for hours
//! while every other machine showed nothing wrong (ar-10155).

use std::path::{Path, PathBuf};

use agent_core::fmt::dur_secs;
use serde::Serialize;
use serde_json::Value;

use crate::display::Shown;
use crate::home::Level;
use crate::queue_verdict::PASS_LATE_SECS;

/// How much of the end of the file is read: a line is under 2 KB, so this holds the holder's last
/// several passes however long the file has grown.
const TAIL_BYTES: u64 = 64 * 1024; // mechanism: a read bound, no operator choice

/// How many stops in a row make the holder red on the dispatch node and the panel: it cannot finish
/// a pass, so a Run now would stop the same way.
const STOPS_RED: usize = 2; // mechanism: one stop can be a slow outlier, two in a row is the unit's cap

/// One step of a pass as its steps line says it: `reap settle-after 483s`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub name: Shown,
    pub secs: u64,
}

/// Runnable work a pass held, counted by the gate id it waits on (gates.tsv) and its cause in
/// words: `project-off 9`, `memory on razer-laptop 3` (headroom's `held_by`, on the steps line).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Held {
    pub kind: String,
    pub cause: Shown,
    pub n: u64,
}

/// The holder's last pass.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pass {
    /// The machine that ran it: the lease holder.
    pub host: String,
    /// When it ended, None when the line's stamp does not parse.
    pub epoch: Option<i64>,
    /// How long it ran.
    pub secs: u64,
    /// The unit stopped it before it ended (RuntimeMaxSec).
    pub stopped: bool,
    /// The outcome it settled last (WORKED, NOOP, BLOCKED, FAILED); None for a stopped pass and
    /// for a line written before the field was.
    pub outcome: Option<String>,
    /// Its passes.jsonl gate: what held a pass that started nothing; empty for a start.
    pub gate: Shown,
    pub started: u64,
    /// Its slowest step; for a stopped pass the step it was in counts, named after the one before.
    pub slowest: Option<Step>,
    /// How many of this host's passes in a row, newest back, stopped: 0 when the last one ended.
    pub stops_in_row: usize,
    /// STOPS_RED or more stops in a row, not stale: the holder cannot finish a pass (red on every
    /// surface).
    pub red: bool,
    /// A stop older than PASS_LATE_SECS at the time it is judged (`at`), or one with no time: no
    /// newer line followed it (the lease moved or the timer stopped), so it says nothing about a
    /// pass started now; it is amber history and a Run now stays.
    pub stale: bool,
    /// What the newest pass that ended held, most first: a stopped pass counts none, so a run of
    /// stops still shows the last count; empty when the newest ended line carries none.
    pub held: Vec<Held>,
}

impl Pass {
    /// The pass judged at `now`: a stale stop is never red.
    pub fn at(mut self, now: i64) -> Pass {
        self.stale = self.stopped && self.epoch.is_none_or(|e| now - e > PASS_LATE_SECS);
        self.red &= !self.stale;
        self
    }
}

/// The dispatch store's pass-steps file.
pub fn path() -> PathBuf {
    crate::boards::dispatch_dir().join("pass-steps.jsonl")
}

/// The steps of a steps line, `reap wait 50s, ..., headroom, candidates and hosts 19s`: a step ends
/// at its `<N>s`, so a comma inside a step's name stays in the name.
pub fn steps(line: &str) -> Vec<Step> {
    let (mut out, mut name) = (vec![], String::new());
    for part in line.split(", ") {
        if !name.is_empty() {
            name.push_str(", ");
        }
        name.push_str(part);
        let timed = name.rsplit_once(' ').and_then(|(n, t)| {
            let secs = t.strip_suffix('s')?.parse::<u64>().ok()?;
            Some((n.to_string(), secs))
        });
        if let Some((n, secs)) = timed {
            out.push(Step {
                name: Shown::name(&n),
                secs,
            });
            name.clear();
        }
    }
    out
}

/// The slowest step of a line; a stopped pass's open step counts, named after the step before it.
fn slowest(v: &Value) -> Option<Step> {
    let mut all = steps(v["steps"].as_str().unwrap_or_default());
    if v["stopped"] == true {
        let open = v["open"].as_u64().unwrap_or(0);
        let name = all.last().map_or("the first step".into(), |s| {
            format!("the step after {}", s.name.full())
        });
        all.push(Step {
            name: Shown::name(&name),
            secs: open,
        });
    }
    // The first of the slowest: max_by_key keeps the last of equals, so reverse first.
    all.into_iter().rev().max_by_key(|s| s.secs)
}

/// The held counts of a steps line, None when it carries none (a stopped pass, an older line).
fn held(v: &Value) -> Option<Vec<Held>> {
    let all = v["held"].as_array()?;
    Some(
        all.iter()
            .filter_map(|h| {
                let kind = h["kind"].as_str()?.to_string();
                let cause = h["cause"].as_str().unwrap_or(&kind).to_string();
                let n = h["n"].as_u64().filter(|n| *n > 0)?;
                Some(Held {
                    cause: Shown::name(&cause),
                    kind,
                    n,
                })
            })
            .collect(),
    )
}

/// The holder's last pass from the file's text: the newest line, and that host's lines before it
/// for the stops in a row. None when no line parses.
pub fn last(text: &str) -> Option<Pass> {
    let mut lines = text
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let v = lines.next()?;
    let host = v["host"].as_str().unwrap_or_default().to_string();
    let stopped = v["stopped"] == true;
    let older: Vec<Value> = lines.collect();
    let stops_in_row = if stopped {
        let before = older
            .iter()
            .filter(|l| l["host"].as_str() == Some(host.as_str()))
            .take_while(|l| l["stopped"] == true)
            .count();
        before + 1
    } else {
        0
    };
    // The newest pass that ended says what is held now; a stopped one counted nothing, so it is
    // passed over. An ended line with no count (headroom unread, an older line) holds none: an
    // older pass's count is not today's.
    let held = std::iter::once(&v)
        .chain(&older)
        .find(|l| l["stopped"] != true)
        .and_then(held)
        .unwrap_or_default();
    Some(Pass {
        epoch: v["ts"].as_str().and_then(crate::fleet::ts),
        secs: v["secs"].as_u64().unwrap_or(0),
        stopped,
        outcome: v["outcome"].as_str().map(str::to_string),
        gate: Shown::note(v["gate"].as_str().unwrap_or_default()),
        started: v["started"].as_u64().unwrap_or(0),
        slowest: slowest(&v),
        stops_in_row,
        red: stops_in_row >= STOPS_RED,
        stale: false,
        held,
        host,
    })
}

/// The holder's last pass read from `path` and judged at `now`, None when no pass is recorded yet,
/// or why it could not be read.
pub fn read(path: &Path, now: i64) -> Result<Option<Pass>, String> {
    crate::fleet::tail(path, TAIL_BYTES).map(|(t, _)| last(&t).map(|p| p.at(now)))
}

/// The holder's last pass in words at `now`, with its level: a finished pass is Ok with its age, run
/// time, outcome, gate and starts; a stopped one is amber, or red for two or more stops in a row,
/// and amber again once stale (Pass::at).
pub(crate) fn says(p: &Pass, now: i64) -> (Level, String) {
    let (run, age) = (
        dur_secs(p.secs as f64),
        p.epoch
            .map_or("-".into(), |e| dur_secs((now - e).max(0) as f64)),
    );
    if !p.stopped {
        let outcome = p.outcome.as_deref().unwrap_or("no outcome");
        let gate = match p.gate.full() {
            "" => String::new(),
            g => format!(" ({g})"),
        };
        let text = format!(
            "Last pass on {} {age} ago: ran {run}, {outcome}{gate}, {} started",
            p.host, p.started
        );
        return (Level::Ok, text);
    }
    let slow = p.slowest.as_ref().map_or(String::new(), |s| {
        format!(
            ", slowest step {} {}",
            s.name.full(),
            dur_secs(s.secs as f64)
        )
    });
    if p.stale {
        let text = format!(
            "{}'s last dispatch pass, {age} ago, was stopped at {run}{slow}; no pass has ended since",
            p.host
        );
        return (Level::Warn, text);
    }
    if p.red {
        let n = p.stops_in_row;
        let text = format!(
            "{}'s last {n} dispatch passes were stopped before they ended: the last ran {run}, {age} ago{slow}",
            p.host
        );
        return (Level::Red, text);
    }
    (
        Level::Warn,
        format!(
            "{}'s last dispatch pass was stopped at {run}, {age} ago{slow}",
            p.host
        ),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The store's file on 2026-12-17, lines 193 to 197 as written: razer-laptop's last pass before
    /// the lease moved (a line older than the outcome field), then ctl-hel1's four, each stopped
    /// by its unit, three at 1800 s.
    pub(crate) const STOPPED_ON_HEL1: &str = concat!(
        r#"{"ts":"2026-12-17T10:35:59-08:00","host":"razer-laptop","secs":257,"stopped":false,"steps":"reap wait 0s, reap rows 1s, reap jobs 0s, reap settle-after 14s, reap ask-held 0s, reap landed 1s, reap sessions 23s, reap replays 0s, reap orphans 2s, reap held rows 2s, reap answered gates 2s, reap moved gates 1s, reap plans 5s, reap epics 3s, scan 1s, gates 1s, pulled 1s, jobs 0s, triage 38s, beside 3s, pace 0s, room 15s, hosts 1s, candidates 9s, asks 1s, preempt 0s, top-ups 3s, floors 16s, queue (0 started) 20s, fill 35s, rest (0 started) 16s, share 10s, exits 0s, route 14s, adopt 0s, judge 0s, headroom, candidates and hosts 19s","open":0}"#,
        "\n",
        r#"{"ts":"2026-12-17T11:16:47-08:00","host":"ctl-hel1","secs":1800,"stopped":true,"steps":"reap wait 2s, reap rows 120s, reap jobs 30s, reap settle-after 574s, reap ask-held 39s, reap landed 62s, reap sessions 558s, reap replays 3s, reap orphans 85s, reap held rows 72s, reap answered gates 120s, reap moved gates 63s","open":68}"#,
        "\n",
        r#"{"ts":"2026-12-17T11:21:56-08:00","host":"ctl-hel1","secs":292,"stopped":true,"steps":"reap wait 4s, reap rows 146s, reap jobs 18s","open":98}"#,
        "\n",
        r#"{"ts":"2026-12-17T12:25:37-08:00","host":"ctl-hel1","secs":1800,"stopped":true,"steps":"reap wait 2s, reap rows 36s, reap jobs 11s, reap settle-after 567s, reap ask-held 9s, reap landed 15s, reap sessions 177s, reap replays 1s, reap orphans 67s, reap held rows 140s, reap answered gates 120s, reap moved gates 179s","open":469}"#,
        "\n",
        r#"{"ts":"2026-12-17T12:56:26-08:00","host":"ctl-hel1","secs":1802,"stopped":true,"steps":"reap wait 7s, reap rows 51s, reap jobs 10s, reap settle-after 483s, reap ask-held 52s, reap landed 178s, reap sessions 774s, reap replays 2s, reap orphans 75s, reap held rows 29s, reap answered gates 63s, reap moved gates 48s","open":15}"#,
        "\n",
    );

    /// 2026-12-17's facts (ar-10156): razer-laptop's pass ended starting nothing, holding 9 items
    /// project-off and 3 on its memory, then ctl-hel1's four passes were stopped at 1800 s.
    pub(crate) fn held_on_razer() -> String {
        STOPPED_ON_HEL1.replacen(
            r#""open":0}"#,
            r#""open":0,"held":[{"kind":"project-off","cause":"project-off","n":9},{"kind":"units","cause":"memory on razer-laptop","n":3},{"kind":"pace","n":0}]}"#,
            1,
        )
    }

    #[test]
    fn held_is_the_newest_ended_pass_count_by_cause_through_the_stops_after_it() {
        let p = last(&held_on_razer()).unwrap();
        assert_eq!((p.host.as_str(), p.stopped), ("ctl-hel1", true));
        let held: Vec<_> = p
            .held
            .iter()
            .map(|h| (h.kind.as_str(), h.cause.full(), h.n))
            .collect();
        // A cause of no items is no hold; a cause the pass left out is its kind.
        assert_eq!(
            held,
            [
                ("project-off", "project-off", 9),
                ("units", "memory on razer-laptop", 3)
            ]
        );
        // NEGATIVE CONTROL: passes that never carried a count hold nothing.
        assert!(last(STOPPED_ON_HEL1).unwrap().held.is_empty());
        // NEGATIVE CONTROL: a newer pass that ended with no count (its headroom unread) holds
        // none, never the older pass's 9 and 3.
        let unread = format!(
            "{}{}\n",
            held_on_razer(),
            r#"{"ts":"2026-12-17T13:30:00-08:00","host":"ctl-hel1","secs":40,"stopped":false,"steps":"reap wait 7s","open":0,"held":null}"#
        );
        assert!(last(&unread).unwrap().held.is_empty());
    }

    #[test]
    fn a_step_ends_at_its_seconds_so_a_comma_in_its_name_stays() {
        let s = steps("reap wait 50s, queue (5 started) 140s, headroom, candidates and hosts 19s");
        let names: Vec<_> = s.iter().map(|s| (s.name.full(), s.secs)).collect();
        assert_eq!(
            names,
            [
                ("reap wait", 50),
                ("queue (5 started)", 140),
                ("headroom, candidates and hosts", 19)
            ]
        );
        assert_eq!(steps(""), []);
    }

    #[test]
    fn the_newest_line_is_the_holder_and_its_stops_in_a_row_count_back_to_a_finished_one() {
        let p = last(STOPPED_ON_HEL1).unwrap();
        assert_eq!(
            (p.host.as_str(), p.secs, p.stopped),
            ("ctl-hel1", 1802, true)
        );
        assert_eq!(p.stops_in_row, 4, "all four of ctl-hel1's passes stopped");
        assert_eq!(p.outcome, None, "a stopped pass settled no outcome");
        let s = p.slowest.unwrap();
        assert_eq!((s.name.full(), s.secs), ("reap sessions", 774));
        // A pass of another host between two stops ends neither host's run of them.
        let mixed: Vec<_> = STOPPED_ON_HEL1.lines().skip(1).collect();
        let finished_between = format!(
            "{}\n{}\n{}",
            mixed[2],
            STOPPED_ON_HEL1.lines().next().unwrap(),
            mixed[3]
        );
        assert_eq!(last(&finished_between).unwrap().stops_in_row, 2);
    }

    #[test]
    fn a_stopped_pass_whose_open_step_ran_longest_names_it_after_the_step_before() {
        let one = r#"{"ts":"2026-12-17T12:00:00-08:00","host":"ctl-hel1","secs":1800,"stopped":true,"steps":"reap wait 4s, reap rows 146s","open":1650}"#;
        let p = last(one).unwrap();
        assert_eq!(p.stops_in_row, 1);
        let s = p.slowest.unwrap();
        assert_eq!((s.name.full(), s.secs), ("the step after reap rows", 1650));
    }

    #[test]
    fn a_finished_pass_has_no_stops_and_carries_its_outcome() {
        let fin = r#"{"ts":"2026-12-17T14:00:00-08:00","host":"razer-laptop","secs":678,"stopped":false,"steps":"reap wait 0s, triage 11s","open":0,"outcome":"WORKED","gate":"","started":3}"#;
        let p = last(&format!("{STOPPED_ON_HEL1}{fin}\n")).unwrap();
        assert_eq!(
            (p.host.as_str(), p.stopped, p.stops_in_row),
            ("razer-laptop", false, 0)
        );
        assert_eq!(p.outcome.as_deref(), Some("WORKED"));
        assert_eq!((p.gate.full(), p.started), ("", 3));
        // NEGATIVE CONTROL: a line older than the outcome field reads as no outcome, not as a stop.
        let p = last(STOPPED_ON_HEL1.lines().next().unwrap()).unwrap();
        assert_eq!((p.outcome, p.stopped, p.stops_in_row), (None, false, 0));
    }

    #[test]
    fn a_stop_past_the_pass_cadence_is_stale_and_never_red() {
        let p = last(STOPPED_ON_HEL1).unwrap();
        let end = p.epoch.unwrap();
        let fresh = p.clone().at(end + PASS_LATE_SECS);
        assert_eq!((fresh.red, fresh.stale), (true, false));
        let old = p.clone().at(end + PASS_LATE_SECS + 1);
        assert_eq!((old.red, old.stale, old.stops_in_row), (false, true, 4));
        let undated = Pass { epoch: None, ..p }.at(end);
        assert_eq!((undated.red, undated.stale), (false, true));
        // NEGATIVE CONTROL: a finished pass is never stale, however old.
        let fin = last(STOPPED_ON_HEL1.lines().next().unwrap()).unwrap();
        assert!(!fin.at(end + 86_400).stale);
    }

    #[test]
    fn a_missing_file_is_no_pass_and_the_tail_drops_a_cut_first_line() {
        let d = std::env::temp_dir().join(format!("pass-health-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("pass-steps.jsonl");
        assert_eq!(
            read(&f, 0),
            Ok(None),
            "no pass recorded yet is not an error"
        );
        let pad = format!("{}\n", "x".repeat(TAIL_BYTES as usize));
        std::fs::write(&f, format!("{pad}{STOPPED_ON_HEL1}")).unwrap();
        assert_eq!(read(&f, 0).unwrap().unwrap().host, "ctl-hel1");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
