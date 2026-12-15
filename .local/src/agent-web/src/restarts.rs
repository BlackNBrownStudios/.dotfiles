//! `GET /healthz/restarts`: how often agent-web stopped, read with no key (ar-9579).
//!
//! The record is the unit's start and stop lines that `agent-web-exit` appends (the `unit-exits`
//! store's `agent-web.service.jsonl`, synced to every machine, so it holds every host's lines). A
//! stop is planned when a planner left a reason, or when its result is `success` (a stop someone
//! asked for); any other result (`signal`, `oom-kill`, `exit-code`) is unplanned. A start whose
//! host's line before it was a start is a stop the record missed: the host or the user manager
//! went down and `ExecStopPost` never ran.
//!
//! The kernel's oom_kill count comes from `memory.events` of the cgroup `/proc/self/cgroup` names.
//! With `OOMPolicy=continue` a reader child killed at `MemoryMax` leaves agent-web up, so that kill
//! is never a stop in the record; this count is its only trace. The cgroup lives as long as this
//! start of the unit, so the count is since this start. Nothing in the body comes from a request,
//! and no path: `last_stop` carries the host and the planner's reason as the record holds them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{bad, ApiResult, Shared};

/// The unit whose record this reads: `agent-web-exit`'s `AGENT_WEB_UNIT` default.
const UNIT: &str = "agent-web.service";
/// The days the counts cover.
const WINDOW_DAYS: i64 = 7; // mechanism: the body's field names (`stops_7d`) promise this window

/// Where the route reads: the record, `/proc/self/cgroup`, and the cgroup mount. A test points
/// each at a fixture.
pub struct Sources {
    exits: PathBuf,
    cgroup: PathBuf,
    cgroup_root: PathBuf,
    started: Instant,
}

impl Sources {
    /// The live paths. `AGENT_WEB_EXITS` overrides the record's, as it does for its writer.
    pub fn load() -> Self {
        let exits = agent_core::paths::env_path("AGENT_WEB_EXITS")
            .unwrap_or_else(|| agent_core::store::path("unit-exits").join(format!("{UNIT}.jsonl")));
        Self::at(exits, "/proc/self/cgroup".into(), "/sys/fs/cgroup".into())
    }

    pub fn at(exits: PathBuf, cgroup: PathBuf, cgroup_root: PathBuf) -> Self {
        Self {
            exits,
            cgroup,
            cgroup_root,
            started: Instant::now(),
        }
    }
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
}

impl Line {
    fn planned(&self) -> bool {
        self.reason.is_some() || self.result.as_deref() == Some("success")
    }

    /// The body's `last_stop`.
    fn json(&self) -> Value {
        json!({
            "at": self.at,
            "host": self.host,
            "result": self.result,
            "code": self.code,
            "status": self.status,
            "reason": self.reason,
            "planned": self.planned(),
        })
    }
}

/// The counts over a record's text at `now`. A line that is not a record line is counted in
/// `skipped_lines`, never dropped unseen.
fn summarize(text: &str, now: DateTime<Utc>) -> Value {
    let mut skipped = 0u64;
    let lines: Vec<(DateTime<Utc>, Line)> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let parsed = serde_json::from_str::<Line>(l).ok().and_then(|line| {
                let at = DateTime::parse_from_rfc3339(&line.at)
                    .ok()?
                    .with_timezone(&Utc);
                matches!(line.event.as_str(), "start" | "stop").then_some((at, line))
            });
            if parsed.is_none() {
                skipped += 1;
            }
            parsed
        })
        .collect();
    // store-sync merges each host's lines as a union, which keeps one host's lines in the order it
    // wrote them but may interleave hosts, so each host is read in file order, never re-sorted
    // by `at`: a restart's stop and start often share one second.
    let since = now - chrono::TimeDelta::days(WINDOW_DAYS);
    let (mut stops, mut unplanned, mut unrecorded) = (0u64, 0u64, 0u64);
    let mut before: HashMap<&str, &str> = HashMap::new();
    for (at, l) in &lines {
        let host = l.host.as_deref().unwrap_or("");
        let prev = before.insert(host, l.event.as_str());
        if *at < since {
            continue;
        }
        match l.event.as_str() {
            "stop" => {
                stops += 1;
                unplanned += u64::from(!l.planned());
            }
            _ => unrecorded += u64::from(prev == Some("start")),
        }
    }
    // The latest by `at`; on a tie, the later in the file.
    let last_stop = lines
        .iter()
        .filter(|(_, l)| l.event == "stop")
        .max_by_key(|(at, _)| *at);
    json!({
        "stops_7d": stops,
        "unplanned_7d": unplanned,
        "unrecorded_7d": unrecorded,
        "last_stop": last_stop.map(|(_, l)| l.json()),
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

/// The `/healthz/restarts` document, read now.
fn report(s: &Sources) -> Value {
    let read = std::fs::read_to_string(&s.exits);
    let mut body = summarize(read.as_deref().unwrap_or(""), Utc::now());
    body["recorded"] = read.is_ok().into();
    // A record that is there but unreadable says why (the error's kind, never its path), so a watch
    // tells it from no record without a journal line per poll.
    body["record_error"] = match &read {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => e.kind().to_string().into(),
        _ => Value::Null,
    };
    body["up_secs"] = s.started.elapsed().as_secs().into();
    body["oom_kill"] = oom_kills(&s.cgroup, &s.cgroup_root).into();
    body
}

/// `GET /healthz/restarts`: the stop record and the cgroup's oom_kill count, for a watch that
/// holds no credential.
pub async fn health(State(s): State<Shared>) -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(move || Json(report(&s.restarts)))
        .await
        .map_err(|e| {
            bad(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("restart record: {e}"),
            )
        })
}
