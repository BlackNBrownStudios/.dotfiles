//! The reader of a unit's stop record (the `unit-exits` store) and the oom_kill count of a cgroup,
//! which agent-web serves on `/healthz/restarts` (ar-9579).
//!
//! The record is the start and stop lines `agent-web-exit` appends to `<unit>.jsonl`, synced to
//! every machine, so it holds every host's lines. A stop is planned when a planner left a reason,
//! or when its result is `success` (a stop someone asked for); any other result (`signal`,
//! `oom-kill`, `exit-code`) is unplanned. A start whose host's line before it was a start is a stop
//! the record missed: the host or the user manager went down and `ExecStopPost` never ran. A stop
//! line with a `count` is a restart loop the writer folded: `count` identical stops, the first at
//! `at` and the latest at `last`, so it counts `count` times and is dated by `last`. The writer
//! rewrites that line in place, and a union merge of two hosts' tails can keep two of its versions:
//! stop lines of one host with one `at` are one stop, read at the largest count.
//!
//! The kernel's oom_kill count comes from `memory.events` of the cgroup a `/proc/<pid>/cgroup`
//! names. Under `OOMPolicy=continue` a child killed at `MemoryMax` leaves the unit up, so that kill
//! is never a stop in the record; this count is its only trace. The document holds no path: its
//! `last_stop` carries the host and the planner's reason as the record holds them. `last_unplanned`
//! is the latest unplanned stop and `last_unrecorded` the latest missed stop's start, so a watch
//! can date either one even after a planned restart has become `last_stop` (ar-9580).

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

/// The days the counts cover.
const WINDOW_DAYS: i64 = 7; // mechanism: the document's field names (`stops_7d`) promise this window

/// `<unit>.jsonl` in the `unit-exits` store, the file `agent-web-exit` writes for `unit`.
pub fn record_path(unit: &str) -> PathBuf {
    agent_core::store::path("unit-exits").join(format!("{unit}.jsonl"))
}

/// One line of the record, as `agent-web-exit` writes it.
#[derive(Deserialize)]
struct Line {
    at: String,
    #[serde(default)]
    host: Option<String>,
    event: String,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    code: Option<Value>,
    #[serde(default)]
    status: Option<Value>,
    #[serde(default)]
    reason: Option<String>,
    /// A folded restart loop: how many identical stops the line stands for.
    #[serde(default)]
    count: Option<u64>,
    /// A folded restart loop: when the latest of them was.
    #[serde(default)]
    last: Option<String>,
}

impl Line {
    fn planned(&self) -> bool {
        self.reason.is_some() || self.result.as_deref() == Some("success")
    }

    /// The stops the line stands for: 1, or a folded loop's count.
    fn times(&self) -> u64 {
        self.count.unwrap_or(1).max(1)
    }

    /// The document's `last_stop`: `at` is the latest stop, `first_at` a folded loop's first.
    fn json(&self) -> Value {
        json!({
            "at": self.last.as_deref().unwrap_or(&self.at),
            "first_at": self.last.as_ref().map(|_| &self.at),
            "count": self.times(),
            "host": self.host,
            "result": self.result,
            "code": self.code,
            "status": self.status,
            "reason": self.reason,
            "planned": self.planned(),
        })
    }

    /// A record line with its latest time, None for anything else.
    fn parse(text: &str) -> Option<(DateTime<Utc>, Line)> {
        let line = serde_json::from_str::<Line>(text).ok()?;
        let at = DateTime::parse_from_rfc3339(line.last.as_deref().unwrap_or(&line.at))
            .ok()?
            .with_timezone(&Utc);
        matches!(line.event.as_str(), "start" | "stop").then_some((at, line))
    }
}

/// A record's lines in file order, each with its latest time, and how many were skipped (a line
/// that is not UTF-8, which is None, or not a record line). Stop lines of one host with one `at` are two
/// versions of one folded stop a union merge kept: the one with the larger count stands.
fn read_lines(text: impl Iterator<Item = Option<String>>) -> (Vec<(DateTime<Utc>, Line)>, u64) {
    let mut skipped = 0u64;
    let mut lines: Vec<(DateTime<Utc>, Line)> = Vec::new();
    let mut stop_at: HashMap<(Option<String>, String), usize> = HashMap::new();
    for l in text.filter(|l| l.as_deref().is_none_or(|l| !l.trim().is_empty())) {
        let Some((at, line)) = l.as_deref().and_then(Line::parse) else {
            skipped += 1;
            continue;
        };
        if line.event == "stop" {
            let key = (line.host.clone(), line.at.clone());
            if let Some(&i) = stop_at.get(&key) {
                if line.times() > lines[i].1.times() {
                    lines[i] = (at, line);
                }
                continue;
            }
            stop_at.insert(key, lines.len());
        }
        lines.push((at, line));
    }
    (lines, skipped)
}

/// The counts over a record's lines at `now`. A line that is not a record line is counted in
/// `skipped_lines`, never dropped unseen.
fn summarize(text: impl Iterator<Item = Option<String>>, now: DateTime<Utc>) -> Value {
    let (lines, skipped) = read_lines(text);
    // store-sync merges each host's lines as a union, which keeps one host's lines in the order it
    // wrote them but may interleave hosts, so each host is read in file order, never re-sorted
    // by `at`: a restart's stop and start often share one second.
    let since = now - chrono::TimeDelta::days(WINDOW_DAYS);
    let (mut stops, mut unplanned, mut unrecorded) = (0u64, 0u64, 0u64);
    let mut before: HashMap<&str, &str> = HashMap::new();
    let mut last_unrecorded: Option<&(DateTime<Utc>, Line)> = None;
    for entry @ (at, l) in &lines {
        let host = l.host.as_deref().unwrap_or("");
        let prev = before.insert(host, l.event.as_str());
        let missed = l.event == "start" && prev == Some("start");
        // The latest by `at`; on a tie, the later in the file.
        if missed && last_unrecorded.is_none_or(|(t, _)| at >= t) {
            last_unrecorded = Some(entry);
        }
        if *at < since {
            continue;
        }
        match l.event.as_str() {
            "stop" => {
                stops += l.times();
                unplanned += if l.planned() { 0 } else { l.times() };
            }
            _ => unrecorded += u64::from(missed),
        }
    }
    // The latest by `at`; on a tie, the later in the file.
    let last = |unplanned_only: bool| {
        lines
            .iter()
            .filter(|(_, l)| l.event == "stop" && !(unplanned_only && l.planned()))
            .max_by_key(|(at, _)| *at)
            .map(|(_, l)| l.json())
    };
    json!({
        "stops_7d": stops,
        "unplanned_7d": unplanned,
        "unrecorded_7d": unrecorded,
        "last_stop": last(false),
        "last_unplanned": last(true),
        "last_unrecorded": last_unrecorded.map(|(_, l)| json!({"at": l.at, "host": l.host})),
        "skipped_lines": skipped,
    })
}

/// `oom_kill` from `memory.events` of the cgroup v2 path `cgroup` (a `/proc/<pid>/cgroup`'s
/// text) names under `root`; None when any of it cannot be read.
fn oom_kills(cgroup: &Path, root: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(cgroup).ok()?;
    let rel = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    let events = root
        .join(rel.trim().trim_start_matches('/'))
        .join("memory.events");
    let text = std::fs::read_to_string(events).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("oom_kill "))
        .and_then(|n| n.trim().parse().ok())
}

/// The document over the record at `exits` and the cgroup `cgroup` names under `cgroup_root`,
/// read now: `recorded` (false: no record, all counts 0), `record_error` (the read error's kind,
/// never its path, when the record is there but unreadable), the counts, `last_stop`,
/// `last_unplanned`, `last_unrecorded`, `oom_kill`.
pub fn report(exits: &Path, cgroup: &Path, cgroup_root: &Path) -> Value {
    let now = Utc::now();
    let mut error = None;
    let opened = File::open(exits);
    let mut body = match &opened {
        Ok(f) => summarize(
            crate::jsonl::lines(BufReader::new(f))
                .map_while(|l| l.map_err(|e| error = Some(e.kind())).ok()),
            now,
        ),
        Err(e) => {
            error = Some(e.kind()).filter(|k| *k != std::io::ErrorKind::NotFound);
            summarize(std::iter::empty(), now)
        }
    };
    body["recorded"] = (opened.is_ok() && error.is_none()).into();
    body["record_error"] = error.map(|k| k.to_string()).into();
    body["oom_kill"] = oom_kills(cgroup, cgroup_root).into();
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    /// One clock read for every test: at() read Utc::now() per call, so a second boundary crossed
    /// between building the lines and building the want failed the compare by one second.
    static NOW: LazyLock<chrono::DateTime<Utc>> = LazyLock::new(Utc::now);

    fn at(h: i64) -> String {
        (*NOW - chrono::TimeDelta::hours(h))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    }

    #[test]
    fn a_same_second_restart_is_no_missed_stop_and_a_bad_line_is_counted() {
        let t = at(1);
        let lines = [
            Some(format!(
                r#"{{"at":"{}","host":"a","event":"start"}}"#,
                at(5)
            )),
            Some(format!(
                r#"{{"at":"{t}","host":"a","event":"stop","result":"success","reason":"autopull: new agent-web"}}"#
            )),
            Some(format!(r#"{{"at":"{t}","host":"a","event":"start"}}"#)),
            None,
            Some("{}".into()),
            Some(String::new()),
        ];
        let h = summarize(lines.into_iter(), *NOW);
        assert_eq!(
            (
                &h["stops_7d"],
                &h["unplanned_7d"],
                &h["unrecorded_7d"],
                &h["skipped_lines"]
            ),
            (&1.into(), &0.into(), &0.into(), &2.into()),
            "{h}"
        );
        assert_eq!(h["last_stop"]["planned"], true, "{h}");
        assert!(h["last_unplanned"].is_null(), "{h}");
        assert!(h["last_unrecorded"].is_null(), "{h}");
    }

    #[test]
    fn a_folded_restart_loop_counts_each_stop_and_is_dated_by_its_latest() {
        let lines = [
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(6)),
            format!(
                r#"{{"at":"{}","host":"a","event":"stop","result":"exit-code","code":"exited","status":"1","count":20,"last":"{}"}}"#,
                at(5),
                at(1)
            ),
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(1)),
        ];
        let h = summarize(lines.into_iter().map(Some), *NOW);
        assert_eq!(
            (&h["stops_7d"], &h["unplanned_7d"], &h["unrecorded_7d"]),
            (&20.into(), &20.into(), &0.into()),
            "{h}"
        );
        assert_eq!(
            (
                &h["last_unplanned"]["at"],
                &h["last_unplanned"]["first_at"],
                &h["last_unplanned"]["count"]
            ),
            (&at(1).into(), &at(5).into(), &20.into()),
            "{h}"
        );
    }

    #[test]
    fn two_versions_of_one_folded_stop_a_union_merge_kept_are_one_stop() {
        let first = at(5);
        let stop = |count: u64, last: i64| {
            format!(
                r#"{{"at":"{first}","host":"a","event":"stop","result":"exit-code","count":{count},"last":"{}"}}"#,
                at(last)
            )
        };
        let lines = [
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(6)),
            stop(6, 2),
            stop(5, 3),
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(2)),
        ];
        let h = summarize(lines.into_iter().map(Some), *NOW);
        assert_eq!(
            (
                &h["stops_7d"],
                &h["unrecorded_7d"],
                &h["last_stop"]["count"]
            ),
            (&6.into(), &0.into(), &6.into()),
            "{h}"
        );
    }

    #[test]
    fn a_planned_restart_after_a_kill_or_a_missed_stop_leaves_both_datable() {
        let lines = [
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(6)),
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(4)),
            format!(
                r#"{{"at":"{}","host":"a","event":"stop","result":"signal"}}"#,
                at(3)
            ),
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(3)),
            format!(
                r#"{{"at":"{}","host":"a","event":"stop","result":"success","reason":"autopull: new agent-web"}}"#,
                at(1)
            ),
            format!(r#"{{"at":"{}","host":"a","event":"start"}}"#, at(1)),
        ];
        let h = summarize(lines.into_iter().map(Some), *NOW);
        assert_eq!(h["last_stop"]["planned"], true, "{h}");
        assert_eq!(
            (&h["last_unplanned"]["at"], &h["last_unplanned"]["result"]),
            (&at(3).into(), &"signal".into()),
            "{h}"
        );
        assert_eq!(
            (&h["last_unrecorded"]["at"], &h["last_unrecorded"]["host"]),
            (&at(4).into(), &"a".into()),
            "{h}"
        );
    }
}
