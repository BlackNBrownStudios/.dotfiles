//! Where a session spent its time, and what it waits on at its last entry.

use std::path::Path;

use serde_json::Value;

use super::ask::HUMAN_TOOLS;
use super::read::{content_blocks, iso_epoch, read};

mod classes;
pub(super) mod shell;
#[cfg(test)]
mod tests;

pub use classes::Commands;
use classes::{job_patterns, job_wait, time_use_conf, wrapper_wait};

/// A gap between entries shorter than this is the session working; a longer one was a wait,
/// and what was still running says for what.
const WORK_GAP_SECS: u64 = 300;

/// How far past a gap's end to look for the entry that says who ended it.
const WAKE_SECS: u64 = 60;

/// A job open longer than this is taken as gone: a session can die with no record of it. The
/// longest real ones run about 5 hours (p99, 1782 background commands, 2026-10-30).
const JOB_MAX_SECS: u64 = 12 * 3600;

/// In the notification a resumed session gets for each job that died with the old process.
const SESSION_ENDED: &str = "before the previous session ended";

/// `toolUseResult` fields that mean the call went on in the background under that id.
const BACKGROUND_IDS: [&str; 4] = [
    "backgroundTaskId",
    "taskId",
    "resumedAgentId",
    "revivedAgentId",
];

/// Minutes of a session's closed gaps, by what it was waiting on. The open gap since the last
/// entry is not here: IDLE already shows it, and what ends it is not known yet.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub struct TimeUse {
    pub work_min: u64,
    /// A job whose command `time-use.conf` calls a merge gate was running.
    pub gate_min: u64,
    /// A job whose command `time-use.conf` calls a test run was running.
    pub test_min: u64,
    /// Any other background job or foreground tool was running.
    pub jobs_min: u64,
    /// An AskUserQuestion or ExitPlanMode was open, or nothing was running and a prompt was typed.
    pub human_min: u64,
    /// Nothing was running: a peer's message or some other record woke it.
    pub parked_min: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Wait {
    Work,
    Gate,
    Test,
    Jobs,
    Human,
    Parked,
    /// Only a `build` line of the conf yields this, and `open_job` turns it into a `Jobs` job
    /// with `build` set: time_use counts a build as `jobs`, so this is never a `secs` index.
    Build,
    /// A `poll` line of the conf, a pattern's kind only: `job_wait` yields `Gate` for it.
    Poll,
}

/// A tool call still running. Holds what it counts as, never its command, which can hold a secret.
struct Job {
    tool_id: String,
    task_id: Option<String>,
    wait: Wait,
    /// A background subagent: its session is idle while the subagent works.
    agent: bool,
    /// A command a `build` line of `time-use.conf` names: counted as `jobs`, reported as `build`.
    build: bool,
    since: u64,
}

pub fn time_use_at(path: &Path) -> TimeUse {
    time_use(&read(path), &job_patterns(&time_use_conf()))
}

/// Split the transcript's elapsed time. Reads every line, so it stays on substring checks and
/// parses only lines that start or end a job, and around a long gap. The first `"timestamp":"`
/// on a line is the entry's own (escaped copies inside a string do not match); a
/// file-history-snapshot has only a nested one. The running max keeps a burst written out of
/// order from reading as a gap. A gap is counted before its last line can end a job.
fn time_use(text: &str, patterns: &[(Wait, &str)]) -> TimeUse {
    walk(text, patterns).0
}

/// `walk` under the shipped `time-use.conf`.
pub(super) fn time_use_and_open_job(text: &str) -> (TimeUse, &'static str) {
    walk(text, &job_patterns(&time_use_conf()))
}

/// time_use, plus the class of what is still open at the last entry (FleetInfo::open_job).
fn walk(text: &str, patterns: &[(Wait, &str)]) -> (TimeUse, &'static str) {
    let lines: Vec<&str> = text.lines().filter(|l| !skipped_entry(l)).collect();
    let mut secs = [0u64; 6];
    let mut last: Option<u64> = None;
    let mut jobs: Vec<Job> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let at = entry_epoch(line);
        if let (Some(at), Some(prev)) = (at, last) {
            if at > prev {
                let gap = at - prev;
                let wait = if gap < WORK_GAP_SECS {
                    Wait::Work
                } else {
                    gap_wait(&lines[i..], prev, at, &mut jobs)
                };
                secs[wait as usize] += gap;
            }
        }
        last = last.max(at);
        track_jobs(line, last.unwrap_or(0), patterns, &mut jobs);
    }
    let open = open_class(&jobs, last.unwrap_or(0));
    let [work, gate, test, jobs, human, parked] = secs.map(|s| s / 60);
    (
        TimeUse {
            work_min: work,
            gate_min: gate,
            test_min: test,
            jobs_min: jobs,
            human_min: human,
            parked_min: parked,
        },
        open,
    )
}

/// The strongest wait among the jobs open at `last`, skipping any older than JOB_MAX_SECS.
fn open_class(jobs: &[Job], last: u64) -> &'static str {
    let live: Vec<&Job> = jobs
        .iter()
        .filter(|j| last.saturating_sub(j.since) < JOB_MAX_SECS)
        .collect();
    let has = |w: Wait| live.iter().any(|j| j.wait == w);
    if has(Wait::Human) {
        "human"
    } else if has(Wait::Gate) {
        "gate"
    } else if has(Wait::Test) {
        "test"
    } else if live.iter().any(|j| j.build) {
        "build"
    } else if live.iter().any(|j| j.agent) {
        "agent"
    } else if live.is_empty() {
        "none"
    } else {
        "jobs"
    }
}

/// A subagent's entry, or a snapshot whose only timestamp is nested.
fn skipped_entry(line: &str) -> bool {
    line.contains("\"isSidechain\":true") || line.starts_with("{\"type\":\"file-history-snapshot\"")
}

fn entry_epoch(line: &str) -> Option<u64> {
    const KEY: &str = "\"timestamp\":\"";
    line.find(KEY)
        .and_then(|i| line.get(i + KEY.len()..))
        .and_then(|rest| rest.split('"').next())
        .and_then(iso_epoch)
}

/// Keep the open jobs current with one entry.
fn track_jobs(line: &str, at: u64, patterns: &[(Wait, &str)], jobs: &mut Vec<Job>) {
    if !["\"tool_use\"", "\"tool_result\"", "<task-notification>"]
        .iter()
        .any(|k| line.contains(k))
    {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or("");
    match v.get("type").and_then(Value::as_str) {
        Some("assistant") => {
            for c in content_blocks(&v) {
                if c.get("type").and_then(Value::as_str) == Some("tool_use") {
                    open_job(c, cwd, at, patterns, jobs);
                }
            }
        }
        Some("user") => {
            if let Some(s) = v.pointer("/message/content").and_then(Value::as_str) {
                close_notified(s, jobs);
            }
            for c in content_blocks(&v) {
                match c.get("type").and_then(Value::as_str) {
                    Some("tool_result") => tool_returned(&v, c, jobs),
                    Some("text") => {
                        close_notified(c.get("text").and_then(Value::as_str).unwrap_or(""), jobs)
                    }
                    _ => {}
                }
            }
        }
        Some("queue-operation") => {
            close_notified(v.get("content").and_then(Value::as_str).unwrap_or(""), jobs)
        }
        _ => {}
    }
}

fn open_job(call: &Value, cwd: &str, at: u64, patterns: &[(Wait, &str)], jobs: &mut Vec<Job>) {
    let name = call.get("name").and_then(Value::as_str).unwrap_or("");
    let input = call.get("input");
    if name == "TaskStop" {
        let id = input.and_then(|i| i.get("task_id")).and_then(Value::as_str);
        jobs.retain(|j| j.task_id.is_none() || j.task_id.as_deref() != id);
    }
    let command = input
        .and_then(|i| i.get("command"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let wait = if HUMAN_TOOLS.contains(&name) {
        Wait::Human
    } else {
        match job_wait(command, patterns) {
            Wait::Jobs => wrapper_wait(command, cwd, patterns),
            wait => wait,
        }
    };
    let build = wait == Wait::Build;
    let wait = if build { Wait::Jobs } else { wait };
    if let Some(id) = call.get("id").and_then(Value::as_str) {
        let agent = name == "Agent" || name == "Task";
        jobs.push(Job {
            tool_id: id.to_string(),
            task_id: None,
            wait,
            agent,
            build,
            since: at,
        });
    }
}

/// A call's result ends it, unless the result says it went on in the background.
fn tool_returned(entry: &Value, block: &Value, jobs: &mut Vec<Job>) {
    let id = block
        .get("tool_use_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    match background_id(entry) {
        Some(task) => {
            if let Some(job) = jobs.iter_mut().find(|j| j.tool_id == id) {
                job.task_id = Some(task.to_string());
            }
        }
        None => jobs.retain(|j| j.tool_id != id),
    }
}

/// An Agent call reports its id whether or not it waits, so only `isAsync` counts there.
fn background_id(entry: &Value) -> Option<&str> {
    let result = entry.get("toolUseResult")?;
    let id = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    BACKGROUND_IDS.iter().find_map(|k| id(k)).or_else(|| {
        (result.get("isAsync").and_then(Value::as_bool) == Some(true))
            .then(|| id("agentId"))
            .flatten()
    })
}

/// A job's notification ends it. A Monitor's event only reports, and its watch stays open: a
/// status or the watch expiring is what ends one.
fn close_notified(s: &str, jobs: &mut Vec<Job>) {
    if !s.starts_with("<task-notification>")
        || !(s.contains("<status>") || s.contains("Monitor expired"))
    {
        return;
    }
    let (tool, task) = (tag_text(s, "tool-use-id"), tag_text(s, "task-id"));
    jobs.retain(|j| {
        Some(j.tool_id.as_str()) != tool && (task.is_none() || j.task_id.as_deref() != task)
    });
}

fn tag_text<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let rest = s.get(s.find(&open)? + open.len()..)?;
    rest.split('<').next()
}

/// What a long gap was waiting on. A slow model turn is the session working, and an open dialog
/// is you. Otherwise a running job counts, however the gap ended: a peer's message during a
/// gate is still a wait on the gate. With nothing running, what ended the gap says.
fn gap_wait(lines: &[&str], start: u64, end: u64, jobs: &mut Vec<Job>) -> Wait {
    let wake = gap_end(lines, end);
    if wake == Wait::Work {
        return wake;
    }
    // The process that ran them is gone, so nothing was running through this gap.
    if wake_window(lines, end).any(|l| l.contains(SESSION_ENDED)) {
        jobs.clear();
    }
    jobs.retain(|j| start.saturating_sub(j.since) < JOB_MAX_SECS);
    [Wait::Human, Wait::Gate, Wait::Test, Wait::Jobs]
        .into_iter()
        .find(|wait| jobs.iter().any(|j| j.wait == *wait))
        .unwrap_or(wake)
}

fn wake_window<'a>(lines: &'a [&'a str], end: u64) -> impl Iterator<Item = &'a &'a str> {
    lines
        .iter()
        .take_while(move |l| entry_epoch(l).is_none_or(|at| at <= end + WAKE_SECS))
}

/// Who ended a long gap: the first entry at the gap's end that says who woke the session.
/// Bookkeeping lands around it, sometimes first: an `api-request` written just before the prompt
/// it sends, a `system` line for a mistyped command. Past WAKE_SECS those are all there is, and
/// nothing the session was running ended the gap.
fn gap_end(lines: &[&str], end: u64) -> Wait {
    for line in wake_window(lines, end) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(wait) = entry_wait(&v) {
            return wait;
        }
    }
    Wait::Parked
}

/// Who an entry says woke the session, None for bookkeeping.
fn entry_wait(v: &Value) -> Option<Wait> {
    match v.get("type").and_then(Value::as_str)? {
        // A slow model turn is the session working: nothing arrived to end the gap.
        "assistant" => Some(Wait::Work),
        // An enqueue carries the prompt; its dequeue and remove carry nothing.
        "queue-operation" => v
            .get("content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(prompt_wait),
        "user" if v.get("isMeta").and_then(Value::as_bool) == Some(true) => Some(Wait::Parked),
        "user" => match v.pointer("/message/content")? {
            Value::String(s) => Some(prompt_wait(s)),
            Value::Array(blocks) => {
                if blocks
                    .iter()
                    .any(|c| c.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    return Some(Wait::Jobs);
                }
                blocks
                    .iter()
                    .find(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                    .map(|c| prompt_wait(c.get("text").and_then(Value::as_str).unwrap_or("")))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Who a prompt came from, by its opening tag: the harness tags everything it injects.
fn prompt_wait(s: &str) -> Wait {
    if s.starts_with("<task-notification>") && !s.contains(SESSION_ENDED) {
        Wait::Jobs
    } else if !s.starts_with('<') || s.starts_with("<command") || s.starts_with("<local-command") {
        Wait::Human
    } else {
        Wait::Parked
    }
}
