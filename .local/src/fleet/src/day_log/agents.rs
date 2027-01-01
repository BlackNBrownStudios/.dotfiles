//! `agents`: the day's token usage, its sessions' outcomes, the asks open and their age, and last
//! night's runner passes.

use super::{epoch, filled, local, run_json, seam, settings};
use agent_core::fmt::round_to;
use fleet_base::json::{self, count, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The night a runner rollup covers, local time: from the day before to the day.
const NIGHT: (&str, &str) = ("20:00", "07:00");

/// What a token-usage snapshot says about the day, each value null when it has none yet.
pub(super) fn usage(snap: &Value) -> Value {
    let t = snap.at("totals");
    let table = |v: &Value, keys: &[&str]| match v {
        Value::Obj(kv) if !kv.is_empty() => Value::Obj(
            kv.iter()
                .map(|(k, v)| (k.clone(), v.fields(keys)))
                .collect(),
        ),
        _ => Value::Null,
    };
    let tokens = ["context", "responses", "input", "cache_write", "cache_read"];
    Value::obj(vec![
        ("sessions", t.at("sessions").clone()),
        (
            "tokens",
            if filled(t) {
                t.fields(&tokens)
            } else {
                Value::Null
            },
        ),
        ("cost_usd", t.at("cost_usd").clone()),
        ("merged_prs", snap.at("merged_prs").clone()),
        ("cost_per_merged_pr", snap.at("cost_per_merged_pr").clone()),
        ("by_kind", table(snap.at("by_kind"), &["sessions", "turns"])),
        (
            "by_account",
            table(snap.at("by_account"), &["sessions", "cost_usd"]),
        ),
    ])
}

/// The sessions last active in `[start, end)`, each by its newest outcomes row.
pub(super) fn outcome_rows(start: i64, end: i64) -> Result<Vec<Value>, String> {
    let dir = settings::get("DAYLOG_OUTCOMES_DIR");
    if dir.is_empty() {
        return Err("DAYLOG_OUTCOMES_DIR is not set".into());
    }
    let files = crate::outcomes::files(Path::new(&dir))?;
    let rows: Vec<Value> = crate::outcomes::newest(&files, None)?
        .values()
        .filter_map(|text| json::parse(text))
        .filter(|r| {
            let t = r.at("updated_epoch").f();
            start as f64 <= t && t < end as f64
        })
        .collect();
    Ok(rows)
}

pub(super) fn outcomes(start: i64, end: i64) -> Result<Value, String> {
    Ok(tally(&outcome_rows(start, end)?))
}

pub(super) fn tally(rows: &[Value]) -> Value {
    let no_pr: Vec<&Value> = rows.iter().filter(|r| !filled(r.at("prs"))).collect();
    let all: Vec<&Value> = rows.iter().collect();
    let total = |rows: &[&Value], key: &str| rows.iter().map(|r| r.at(key).f()).sum::<f64>();
    let pairs = |v: &Value| match v {
        Value::Obj(kv) => kv.clone(),
        _ => Vec::new(),
    };
    let mut time_use = Value::Obj(Vec::new());
    for (key, minutes) in rows.iter().flat_map(|r| pairs(r.at("time_use"))) {
        let sum = time_use.at(&key).f() + minutes.f();
        time_use.put(&key, Value::Num(round_to(sum, 1)));
    }
    let interrupts = rows
        .iter()
        .map(|r| r.at("corrections").at("interrupts").f())
        .sum();
    let faults = rows
        .iter()
        .flat_map(|r| pairs(r.at("hard_errors")))
        .map(|(_, n)| n.f())
        .sum();
    Value::obj(vec![
        ("sessions", count(rows.len())),
        ("no_pr", count(no_pr.len())),
        (
            "no_pr_with_edits",
            count(no_pr.iter().filter(|r| filled(r.at("edits"))).count()),
        ),
        (
            "no_pr_cost_usd",
            Value::Num(round_to(total(&no_pr, "cost_usd"), 2)),
        ),
        ("prs_merged", Value::Num(total(&all, "prs_merged"))),
        ("reverted_7d", Value::Num(total(&all, "reverted_7d"))),
        ("interrupts", Value::Num(interrupts)),
        ("hard_errors", Value::Num(faults)),
        ("time_use", time_use),
    ])
}

/// How many asks are open, and the middle and the greatest age in hours.
pub(super) fn ask_ages(asks: &Value, now: f64) -> Result<Value, String> {
    let Value::Arr(asks) = asks else {
        return Err("the record's waiting has no asks".into());
    };
    let mut hours = Vec::new();
    for a in asks.iter().filter(|a| filled(a.at("created"))) {
        let at = a.at("created").text();
        let made = epoch(&at).ok_or_else(|| format!("'{at}' is no time"))?;
        hours.push((now - made) / 3600.0);
    }
    hours.sort_by(f64::total_cmp);
    // An age is a measure, so a whole one keeps its place: 2.0, as every record before it has.
    let age = |x: f64| json::parse(&format!("{:?}", round_to(x, 1))).unwrap_or(Value::Null);
    let median = agent_core::median(&hours).map_or(Value::Null, age);
    Ok(Value::obj(vec![
        ("open", count(asks.len())),
        ("age_h_p50", median),
        ("age_h_max", hours.last().map_or(Value::Null, |h| age(*h))),
    ]))
}

/// Runner name to its conf's keys.
type Confs = BTreeMap<String, BTreeMap<String, String>>;

/// Every runner's conf in `dir`, by name: its EFFECT and CALLER, read as sourcing it sets them
/// (`agent_core::conf`); the conf is their one home.
pub(super) fn confs(dir: &str) -> Result<Confs, String> {
    let home = agent_core::session::home();
    let mut out = Confs::new();
    let Ok(list) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for p in list.filter_map(|e| e.ok().map(|e| e.path())) {
        if p.extension().is_some_and(|x| x == "conf") {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            let text = crate::outcomes::read(&p)?;
            let kv = agent_core::conf::kv(&text, &["EFFECT", "CALLER"], &home.to_string_lossy());
            out.insert(name.into_owned(), kv.into_iter().collect());
        }
    }
    Ok(out)
}

/// A log's rows, back through its rotations to the first file that starts `before` the time wanted; a
/// missing log is empty, as on a fresh install.
fn log(var: &str, before: impl Fn(&Value) -> bool) -> Result<Vec<Value>, String> {
    let path = settings::get(var);
    if path.is_empty() {
        return Err(format!("{var} is not set"));
    }
    if !Path::new(&path).exists() {
        return Ok(Vec::new());
    }
    match crate::rotated::back_to(Path::new(&path), before) {
        (text, None) => json::slurp(&text, &path),
        (_, Some(why)) => Err(why),
    }
}

/// Every model call logged from `from` on, with its time.
fn calls_since(from: f64) -> Result<Vec<(f64, Value)>, String> {
    let mut calls = Vec::new();
    let before = |c: &Value| epoch(&c.at("at").text()).is_some_and(|t| t < from);
    for c in log("DAYLOG_CALLS", before)? {
        // A call with no time is of no night.
        if !filled(c.at("at")) {
            continue;
        }
        let at = c.at("at").text();
        let t = epoch(&at).ok_or_else(|| format!("calls.jsonl: '{at}' is no time"))?;
        if from <= t {
            calls.push((t, c));
        }
    }
    Ok(calls)
}

/// The lane `name`'s score in `judge-eval --all --json`. An unreadable judge-eval is "?" on every
/// row, not "-": "-" says the lane has no score.
fn score(judged: &Value, name: &str) -> Value {
    let mut lanes = judged.at("agents").items().iter().rev();
    let mine = lanes.find(|a| a.at("agent").as_str() == Some(name));
    match mine.map(|a| a.dig(&["score_7d", "text"])) {
        Some(v) if filled(v) => v.clone(),
        _ if filled(judged) => Value::Str("-".into()),
        _ => Value::Str("?".into()),
    }
}

/// How a pass ended: its outcome, else FAILED for a result that is not a success.
fn verdict(run: &Value) -> Value {
    match (run.at("outcome"), run.at("result")) {
        (v, _) if filled(v) => v.clone(),
        (_, Value::Null) => Value::Str("-".into()),
        (_, v) if v.as_str() == Some("success") => Value::Str("-".into()),
        _ => Value::Str("FAILED".into()),
    }
}

/// What a pass cost: the calls its runner `name`, or a call `name` makes (CALLER), logged while it
/// ran, null with none.
fn cost(run: &Value, name: &str, calls: &[(f64, Value)], confs: &Confs) -> Value {
    let began = run.at("started").f();
    let done = match run.at("finished") {
        v if filled(v) => v.f(),
        _ => began,
    };
    let made_by = |agent: &str| {
        let caller = confs.get(agent).and_then(|c| c.get("CALLER"));
        agent == name || caller.is_some_and(|by| by == name)
    };
    let mine: Vec<f64> = calls
        .iter()
        .filter(|(t, _)| began <= *t && *t <= done)
        .filter(|(_, c)| c.at("agent").as_str().is_some_and(made_by))
        .map(|(_, c)| c.at("cost_usd").f())
        .collect();
    if mine.is_empty() {
        return Value::Null;
    }
    Value::Num(round_to(mine.iter().sum(), 4))
}

/// Every agentctl runner pass that started in the night before the day, in time order: its verdict
/// from runs.jsonl, its cost, its conf's EFFECT, and its lane's judge-eval score.
pub(super) fn runners(day: &str) -> Result<Value, String> {
    let (start, end) = (local(day, -1, NIGHT.0)?, local(day, 0, NIGHT.1)?);
    let (from, to) = (start as f64, end as f64);
    let began = |r: &Value| r.at("started").as_f64();
    let ended = |r: &Value| r.at("finished").as_f64();
    let mut runs = log("DAYLOG_RUNS", |r| ended(r).is_some_and(|t| t < from))?;
    runs.retain(|r| began(r).is_some_and(|t| t.fract() == 0.0 && from <= t && t < to));
    runs.sort_by(|a, b| a.at("started").f().total_cmp(&b.at("started").f()));

    let confs = confs(&settings::get("DAYLOG_AGENTS_DIR"))?;
    let calls = calls_since(from)?;
    let judged = seam("DAYLOG_JUDGE_CMD", &["--all", "--json"])
        .and_then(|argv| run_json(&argv, &[0]))
        .unwrap_or(Value::Null);
    let passes = runs.iter().map(|r| {
        let name = r.at("name").as_str().unwrap_or("");
        let effect = confs.get(name).and_then(|c| c.get("EFFECT"));
        Value::obj(vec![
            ("at", r.at("started").clone()),
            ("name", Value::Str(name.into())),
            ("verdict", verdict(r)),
            ("cost_usd", cost(r, name, &calls, &confs)),
            (
                "effect",
                effect.map_or(Value::Null, |e| Value::Str(e.clone())),
            ),
            ("score", score(&judged, name)),
        ])
    });
    let passes = Value::Arr(passes.collect());
    Ok(Value::obj(vec![
        ("from", Value::Num(from)),
        ("to", Value::Num(to)),
        ("passes", passes),
    ]))
}
