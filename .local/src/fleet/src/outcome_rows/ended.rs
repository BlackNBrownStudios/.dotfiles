//! `ended`: what the hub's Sessions table lists as ended (hub_core::session_table), for a session
//! with no queue item, a JSON line each, newest first. The Stop-hook registry has a session from its
//! first stop, so it shows the day it ends rather than after the 02:30 run; its outcome row, once
//! written, adds the PR counts and harness, and an opencode or Codex session (no registry row) comes
//! from its outcome row alone. A headless call is not a session: `_runner` in its outcome row, or a
//! transcript whose first entrypoint is sdk-cli before one is written.

use super::{account_dir, newest, unknown, whole, Refused, Stores};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use fleet_base::jsonl;
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;

pub fn answer(s: &Stores, args: &[String]) -> Result<String, Refused> {
    let mut days = 1;
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--days" => days = whole("ended", a, rest.next())?,
            _ => return Err(unknown("ended", a)),
        }
    }
    let since = s.since(days);
    let stopped = stopped(&s.sessions, since)?;
    let outcomes = newest::since(&s.outcomes, since, stopped.keys().cloned().collect())?;
    let runner = |outcome: &Value| outcome.at("project").as_str() == Some("_runner");
    let account = account_dir();

    let mut ended = Vec::new();
    for (id, stop) in &stopped {
        let outcome = outcomes.get(id).unwrap_or(&Value::Null);
        if !runner(outcome) && !headless(stop.at("transcript").as_str().unwrap_or_default()) {
            ended.push(row(stop, outcome, &account));
        }
    }
    for (id, outcome) in &outcomes {
        let new = outcome.at("updated_epoch").f() >= since as f64;
        if new && !stopped.contains_key(id) && !runner(outcome) {
            let keys = [
                "session_id",
                "project",
                "title",
                "harness",
                "account",
                "cost_usd",
                "updated_epoch",
                "prs_merged",
                "prs_open",
            ];
            ended.push(Value::obj(
                keys.iter().map(|k| (*k, outcome.at(k).clone())).collect(),
            ));
        }
    }
    let ended = json::sort_by(ended, |r| Value::Num(-r.at("updated_epoch").f()));
    Ok(jsonl::text(&ended))
}

/// Each session's latest line in the registry (`<store>/<project>/sessions.jsonl`), of those since
/// `since`. A line that is no row is skipped: the Stop hooks of many sessions append to it.
fn stopped(store: &Path, since: i64) -> Result<BTreeMap<String, Value>, String> {
    let mut latest: BTreeMap<String, Value> = BTreeMap::new();
    let files = crate::outcomes::files(store)?;
    for f in files.iter().filter(|f| f.ends_with("sessions.jsonl")) {
        jsonl::lines(f, |line| {
            if !newest::may_be_since(line, r#""updated":"#, since) {
                return ControlFlow::Continue(());
            }
            let row = json::parse(line).unwrap_or(Value::Null);
            let at = row.at("updated").as_f64().filter(|t| *t >= since as f64);
            if let (Some(id), Some(at)) = (row.at("session_id").as_str(), at) {
                let kept = latest.get(id).map(|r| r.at("updated").f());
                if kept.is_none_or(|kept| at >= kept) {
                    latest.insert(id.to_string(), row);
                }
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(latest)
}

/// Whether a transcript's first entrypoint is the SDK's. One that is gone, or that names none, is
/// a session's.
fn headless(transcript: &str) -> bool {
    let mut first = None;
    let _ = jsonl::lines(Path::new(transcript), |line| {
        first = newest::strings(line, r#""entrypoint":"#)
            .next()
            .map(str::to_string);
        match first {
            Some(_) => ControlFlow::Break(()),
            None => ControlFlow::Continue(()),
        }
    });
    first.as_deref() == Some("sdk-cli")
}

/// A registry line and the session's outcome row, null before one is written.
fn row(stop: &Value, outcome: &Value, account: &Ere) -> Value {
    let (none, empty) = (Value::Null, Value::Str(String::new()));
    let dir = account.group(stop.at("transcript").as_str().unwrap_or_default(), 1);
    let (updated, observed) = (stop.at("updated"), outcome.at("updated_epoch"));
    Value::obj(vec![
        ("session_id", stop.at("session_id").clone()),
        ("project", stop.at("project").clone()),
        (
            "title",
            stop.or("title", stop.or("first_prompt", &empty)).clone(),
        ),
        ("harness", outcome.or("harness", &none).clone()),
        (
            "account",
            match dir.is_empty() {
                true => outcome.or("account", &none).clone(),
                false => Value::Str(dir),
            },
        ),
        (
            "cost_usd",
            stop.or("cost_usd", outcome.or("cost_usd", &none)).clone(),
        ),
        (
            "updated_epoch",
            match observed.f() > updated.f() {
                true => observed.clone(),
                false => updated.clone(),
            },
        ),
        ("prs_merged", outcome.at("prs_merged").clone()),
        ("prs_open", outcome.at("prs_open").clone()),
    ])
}
