//! What an ended session said, from the log its harness kept: Claude's transcript, which the Stop-hook
//! registry names, else Codex's rollout, agy's run log or opencode's DB, which nothing registers and
//! each of which is found by the session's id. Where each is kept is `fleet`'s `headless::Stores`.
//! A rollout grows to megabytes, so it is paged by byte like a transcript; an agy step is spread over
//! lines and opencode keeps rows, so those two are read whole and paged by event, and a [`Page`]'s
//! offsets count events.
//!
//! Each store is the machine's own and the fleet lease moves the page between machines, so what is not
//! kept here is asked of the other machines ([`elsewhere`]), each reading its own (`hub conversation`).

use std::collections::HashMap;
use std::path::Path;

use agent_core::transcript::{str_of, tool_input};
use fleet_tools::hosts;
use fleet_tools::outcome_rows::plain_id;
use fleet_tools::session_outcomes::headless::agy::ExitCode;
use fleet_tools::session_outcomes::headless::opencode::{self, Message};
use fleet_tools::session_outcomes::headless::Stores;
use serde_json::Value;

use crate::session_table;
use crate::transcript::{self, page, parse_line, result_text, Event, Page, Want};

/// The page of session `id`'s conversation that `want` asks for; None when no harness on this machine
/// keeps one (the registry is synced, so its row may name a transcript on another).
pub fn of(id: &str, want: Want) -> Result<Option<Page>, String> {
    find(&session_table::registry(), &Stores::load(), id, want)
}

/// The machines that may keep `id`'s conversation when this one does not; none for what is no id.
pub fn elsewhere(id: &str) -> Result<Vec<String>, String> {
    if !plain_id(id) {
        return Ok(vec![]);
    }
    hosts::peers(&hosts::Cfg::from_env())
}

/// `hub conversation`'s words for the page `want` asks for.
pub fn argv(id: &str, want: Want) -> Vec<String> {
    let mut out = vec!["hub".into(), "conversation".into(), id.to_string()];
    let limit = u64::try_from(want.limit).ok();
    for (flag, n) in [
        ("--before", want.before),
        ("--after", want.after),
        ("--limit", limit),
    ] {
        out.extend(
            n.into_iter()
                .flat_map(|n| [flag.to_string(), n.to_string()]),
        );
    }
    out
}

/// [`argv`]'s words after the verb, read back; None for any others.
pub fn asked(args: &[String]) -> Option<(&str, Want)> {
    let (id, flags) = args.split_first()?;
    let mut want = Want {
        before: None,
        after: None,
        limit: 0,
    };
    for pair in flags.chunks(2) {
        let n: u64 = pair.get(1)?.parse().ok()?;
        match pair[0].as_str() {
            "--before" => want.before = Some(n),
            "--after" => want.after = Some(n),
            "--limit" => want.limit = usize::try_from(n).ok()?,
            _ => return None,
        }
    }
    (want.limit > 0 && plain_id(id)).then_some((id.as_str(), want))
}

fn find(registry: &Path, stores: &Stores, id: &str, want: Want) -> Result<Option<Page>, String> {
    let by_byte = |path: &Path, parse: transcript::Parse| {
        let got = page(path, parse, want).map_err(|e| format!("{}: {e}", path.display()));
        got.map(Some)
    };
    if !plain_id(id) {
        return Ok(None);
    }
    let claude = session_table::transcript(registry, id).map(|r| r.path);
    if let Some(path) = claude.filter(|p| p.is_file()) {
        return by_byte(&path, parse_line);
    }
    if let Some(path) = stores.rollout(id)? {
        return by_byte(&path, codex);
    }
    let log = stores.agy.join(format!("{id}.jsonl"));
    if log.is_file() {
        let text = std::fs::read(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        return Ok(slice(agy(&String::from_utf8_lossy(&text)), want));
    }
    // A DB that cannot be read is the answer only when no other holds the session.
    let mut unread = None;
    for db in &stores.opencode {
        match opencode::messages(db, id) {
            Ok(rows) if rows.is_empty() => {}
            Ok(rows) => return Ok(slice(rows.iter().flat_map(message).collect(), want)),
            Err(e) => unread = Some(format!("{db}: {e}")),
        }
    }
    unread.map_or(Ok(None), Err)
}

/// The page of a log read whole; None when it holds nothing anyone said.
fn slice(mut events: Vec<Event>, want: Want) -> Option<Page> {
    if events.is_empty() {
        return None;
    }
    let len = events.len();
    let at = |n: u64| usize::try_from(n).map_or(len, |n| n.min(len));
    let end = want.after.map_or(want.before.map_or(len, at), |_| len);
    let start = want.after.map_or(end.saturating_sub(want.limit), at);
    events.truncate(end);
    Some(Page {
        events: events.split_off(start),
        start: start as u64,
        end: end as u64,
    })
}

fn word(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(String::from)
}

/// What a harness writes over the result of a script that did not finish.
const CODEX_FAILED: [&str; 2] = ["Script failed", "aborted"];

/// Whether a command a script ran exited nonzero. Each one's result is a JSON object in the output,
/// its code before its own `output`, which is escaped, so words a command printed never match; a long
/// result is cut, so the object may not parse.
fn codex_command_failed(out: &str) -> bool {
    out.split(r#"{"chunk_id":"#).skip(1).any(|ran| {
        let head = ran.split(r#""output":"#).next().unwrap_or_default();
        let code = head.split(r#""exit_code":"#).nth(1).unwrap_or_default();
        let code = code.split([',', '}']).next().unwrap_or_default();
        code.trim().parse::<i64>().is_ok_and(|c| c != 0)
    })
}

/// Codex's [`transcript::Parse`]. The talk is read from the finished items, since the `message` records
/// beside them also hold the rules and environment Codex feeds the model as the user.
fn codex(line: &[u8]) -> Vec<Event> {
    let Ok(v) = serde_json::from_slice::<Value>(line) else {
        return vec![];
    };
    let (ts, p) = (v["timestamp"].as_str().unwrap_or(""), &v["payload"]);
    let event = match (v["type"].as_str(), p["type"].as_str()) {
        (Some("event_msg"), Some("item_completed")) => {
            let role = match p["item"]["type"].as_str() {
                Some("UserMessage") => "user",
                Some("AgentMessage") => "assistant",
                _ => return vec![],
            };
            Event::said(ts, role, &result_text(p["item"].get("content")))
        }
        (Some("response_item"), Some("custom_tool_call")) => Event::call(
            ts,
            word(p, "call_id"),
            word(p, "name"),
            &str_of(p.get("input")),
        ),
        (Some("response_item"), Some("function_call")) => {
            let raw = str_of(p.get("arguments"));
            let input = serde_json::from_str(&raw).map_or(raw, |v| tool_input(Some(&v)));
            Event::call(ts, word(p, "call_id"), word(p, "name"), &input)
        }
        (Some("response_item"), Some("custom_tool_call_output" | "function_call_output")) => {
            let out = result_text(p.get("output"));
            let failed =
                CODEX_FAILED.iter().any(|w| out.starts_with(w)) || codex_command_failed(&out);
            Event::result(ts, word(p, "call_id"), &out, failed)
        }
        _ => return vec![],
    };
    vec![event]
}

/// agy's log: a step is written as it runs, its words in pieces and its tool once started and once
/// done. No step has a time, and the prompt is not in the log.
fn agy(text: &str) -> Vec<Event> {
    enum Part {
        Words(String),
        Tool(Event),
    }
    let mut parts: Vec<Part> = vec![];
    // Where each step's words, or its call, are in `parts`.
    let mut at: HashMap<i64, usize> = HashMap::new();
    let mut last = Value::Null;
    let exit = ExitCode::default();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if v["event"] == "result" {
            last = v["result"].clone();
        }
        let s = &v["step_update"];
        let Some(step) = s["step_index"].as_i64() else {
            continue;
        };
        if let Some(more) = s["text_delta"].as_str() {
            match at.get(&step).map(|&i| &mut parts[i]) {
                Some(Part::Words(t)) => t.push_str(more),
                _ => {
                    at.insert(step, parts.len());
                    parts.push(Part::Words(more.to_string()));
                }
            }
        }
        let Some(tool) = word(s, "tool_name") else {
            continue;
        };
        let (id, info) = (Some(step.to_string()), &s["tool_info"]);
        let shell = tool == "run_command";
        at.entry(step).or_insert_with(|| {
            let input = &info["parameters"];
            let main = word(input, "CommandLine").or_else(|| word(input, "Path"));
            let input = main.unwrap_or_else(|| tool_input(Some(input)));
            parts.push(Part::Tool(Event::call("", id.clone(), Some(tool), &input)));
            parts.len() - 1
        });
        parts.extend(agy_result(s, id, shell, &exit).map(Part::Tool));
    }
    let mut events: Vec<Event> = parts
        .into_iter()
        .filter_map(|p| match p {
            Part::Words(t) => (!t.trim().is_empty()).then(|| Event::said("", "assistant", &t)),
            Part::Tool(e) => Some(e),
        })
        .collect();
    events.extend(word(&last, "error").map(|e| stopped("", &e)));
    events
}

/// What agy's finished tool step gave back; None for one still running. A command that exited nonzero
/// is a DONE step, so its output says it failed.
fn agy_result(s: &Value, id: Option<String>, shell: bool, exit: &ExitCode) -> Option<Event> {
    let error = s["state"] == "ERROR";
    if !error && s["state"] != "DONE" {
        return None;
    }
    let info = &s["tool_info"];
    let out = word(info, "output").or_else(|| word(&info["error"], "message"));
    let out = out.unwrap_or_default();
    let failed = error || (shell && exit.of(&out).is_some_and(|c| c != 0.0));
    Some(Event::result("", id, &out, failed))
}

/// The error a run ended on, as its last words.
fn stopped(ts: &str, error: &str) -> Event {
    Event::said(ts, "assistant", &format!("Error: {error}"))
}

/// One opencode record: the user's words, or the model's words and tool calls in order.
fn message(m: &Message) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(&m.data) else {
        return vec![];
    };
    let ts = jiff::Timestamp::from_millisecond(m.at_ms).map_or_else(
        |_| String::new(),
        |t| t.strftime("%Y-%m-%dT%H:%M:%S%.f+00:00").to_string(),
    );
    match m.kind.as_str() {
        "user" => vec![Event::said(&ts, "user", &str_of(v.get("text")))],
        "assistant" => {
            let parts = v["content"].as_array().into_iter().flatten();
            let mut out: Vec<Event> = parts.flat_map(|p| part(&ts, p)).collect();
            out.extend(word(&v["error"], "message").map(|e| stopped(&ts, &e)));
            out
        }
        _ => vec![],
    }
}

fn part(ts: &str, p: &Value) -> Vec<Event> {
    let (id, state) = (word(p, "id"), &p["state"]);
    match p["type"].as_str() {
        Some("text") => vec![Event::said(ts, "assistant", &str_of(p.get("text")))],
        Some("tool") => {
            let input = tool_input(state.get("input"));
            let mut out = vec![Event::call(ts, id.clone(), word(p, "name"), &input)];
            let error = state["status"] == "error";
            if error || state["status"] == "completed" {
                let exit = state["metadata"]["exit"].as_i64();
                let failed = error || exit.is_some_and(|c| c != 0);
                let text = match word(&state["error"], "message") {
                    Some(e) => e,
                    None => result_text(state.get("content")),
                };
                out.push(Event::result(ts, id, &text, failed));
            }
            out
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests;
