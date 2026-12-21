//! `agents`: the day's token usage, its sessions' outcomes, the asks open and their age, and last
//! night's runner passes.

use super::{epoch, filled, local, pick, round, run_json, seam};
use crate::json::{self, count, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The night a runner rollup covers, local time: from the day before to the day.
const NIGHT: (&str, &str) = ("20:00", "07:00");

/// What a token-usage snapshot says about the day, each value null when it has none yet.
pub(super) fn usage(snap: &Value) -> Value {
    let t = snap.at("totals");
    let table = |v: &Value, keys: &[&str]| match v {
        Value::Obj(kv) if !kv.is_empty() => {
            Value::Obj(kv.iter().map(|(k, v)| (k.clone(), pick(v, keys))).collect())
        }
        _ => Value::Null,
    };
    let tokens = ["context", "responses", "input", "cache_write", "cache_read"];
    Value::obj(vec![
        ("sessions", t.at("sessions").clone()),
        (
            "tokens",
            if filled(t) {
                pick(t, &tokens)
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
pub(super) fn outcomes(start: i64, end: i64) -> Result<Value, String> {
    let dir = crate::var("DAYLOG_OUTCOMES_DIR");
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
    Ok(tally(&rows))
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
        time_use.put(&key, Value::Num(round(sum, 1)));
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
            Value::Num(round(total(&no_pr, "cost_usd"), 2)),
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
    let age = |x: f64| json::parse(&format!("{:?}", round(x, 1))).unwrap_or(Value::Null);
    let n = hours.len();
    let median = match n {
        0 => Value::Null,
        n if n % 2 == 1 => age(hours[n / 2]),
        n => age((hours[n / 2 - 1] + hours[n / 2]) / 2.0),
    };
    Ok(Value::obj(vec![
        ("open", count(asks.len())),
        ("age_h_p50", median),
        ("age_h_max", hours.last().map_or(Value::Null, |h| age(*h))),
    ]))
}

/// A runner conf's KEY=value lines, quotes stripped; the conf is the one home of EFFECT and CALLER.
pub(super) fn conf_keys(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
        .map(|(k, v)| {
            let v = v.trim().trim_matches(['\'', '"']);
            (k.to_string(), v.to_string())
        })
        .collect()
}

/// Every runner's conf in `dir`, by name.
fn confs(dir: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let mut out = BTreeMap::new();
    let Ok(list) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for p in list.filter_map(|e| e.ok().map(|e| e.path())) {
        if p.extension().is_some_and(|x| x == "conf") {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            out.insert(name.into_owned(), conf_keys(&crate::outcomes::read(&p)?));
        }
    }
    Ok(out)
}

/// A log's rows; a missing log is empty, as on a fresh install.
fn log(var: &str) -> Result<Vec<Value>, String> {
    let path = crate::var(var);
    if path.is_empty() {
        return Err(format!("{var} is not set"));
    }
    if !Path::new(&path).exists() {
        return Ok(Vec::new());
    }
    json::slurp(&crate::outcomes::read(Path::new(&path))?, &path)
}

/// Every agentctl runner pass that started in the night before the day, in time order: its verdict
/// from runs.jsonl, its cost from the calls it or a call it makes (CALLER) logged while it ran, its
/// conf's EFFECT, and its lane's judge-eval score.
pub(super) fn runners(day: &str) -> Result<Value, String> {
    let (start, end) = (local(day, -1, NIGHT.0)?, local(day, 0, NIGHT.1)?);
    let (from, to) = (start as f64, end as f64);
    let began = |r: &Value| r.at("started").as_f64();
    let mut runs = log("DAYLOG_RUNS")?;
    runs.retain(|r| began(r).is_some_and(|t| t.fract() == 0.0 && from <= t && t < to));
    runs.sort_by(|a, b| a.at("started").f().total_cmp(&b.at("started").f()));

    let confs = confs(&crate::var("DAYLOG_AGENTS_DIR"))?;
    let conf = |name: &str, key: &str| confs.get(name).and_then(|c| c.get(key));
    let mut calls = Vec::new();
    for c in log("DAYLOG_CALLS")? {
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
    let judged = seam("DAYLOG_JUDGE_CMD", &["--all", "--json"])
        .and_then(|argv| run_json(&argv, &[0]))
        .unwrap_or(Value::Null);
    // An unreadable judge-eval is "?" on every row, not "-": "-" says the lane has no score.
    let unscored = if filled(&judged) { "-" } else { "?" };
    let score = |name: &str| {
        let lanes = judged.at("agents").items().iter().rev();
        let mut mine = lanes.filter(|a| a.at("agent").as_str() == Some(name));
        match mine.next().map(|a| a.at("score_7d").at("text")) {
            Some(v) if filled(v) => v.clone(),
            _ => Value::Str(unscored.into()),
        }
    };

    let passes = runs.iter().map(|r| {
        let name = r.at("name").as_str().unwrap_or("");
        let began = r.at("started").f();
        let done = match r.at("finished") {
            v if filled(v) => v.f(),
            _ => began,
        };
        let mine: Vec<f64> = calls
            .iter()
            .filter(|(t, _)| began <= *t && *t <= done)
            .filter(|(_, c)| {
                c.at("agent").as_str().is_some_and(|agent| {
                    agent == name || conf(agent, "CALLER").is_some_and(|by| by == name)
                })
            })
            .map(|(_, c)| c.at("cost_usd").f())
            .collect();
        let verdict = match (r.at("outcome"), r.at("result")) {
            (v, _) if filled(v) => v.clone(),
            (_, Value::Null) => Value::Str("-".into()),
            (_, v) if v.as_str() == Some("success") => Value::Str("-".into()),
            _ => Value::Str("FAILED".into()),
        };
        let cost = if mine.is_empty() {
            Value::Null
        } else {
            Value::Num(round(mine.iter().sum(), 4))
        };
        let effect = conf(name, "EFFECT").map_or(Value::Null, |e| Value::Str(e.clone()));
        Value::obj(vec![
            ("at", r.at("started").clone()),
            ("name", Value::Str(name.into())),
            ("verdict", verdict),
            ("cost_usd", cost),
            ("effect", effect),
            ("score", score(name)),
        ])
    });
    let passes = Value::Arr(passes.collect());
    Ok(Value::obj(vec![
        ("from", Value::Num(from)),
        ("to", Value::Num(to)),
        ("passes", passes),
    ]))
}
