//! The effect ledger (`effect.jsonl` in the bench store) as improve and retro read it. A claim,
//! {type: "claim", at, kpi, subject, from, bound, threshold}, names the row (ar-N) or queue item
//! (item:<slug>) that owns a KPI and the 7d value it started from. A verdict, {type: "verdict", at,
//! kpi, subject, verdict, from, after, pr, bound, threshold}, ends it. A claim is live until its
//! subject has a verdict after it: identity is the subject, never a row's title. The verdict compares
//! values, never the status, so an edit to kpi-thresholds cannot turn a flat result into a pass.

use fleet_base::json::{self, Value};
use std::io::Write;
use std::path::PathBuf;

fn path() -> Result<PathBuf, String> {
    Ok(crate::bench::native::conf::bench_dir()?.join("effect.jsonl"))
}

/// Every line of the ledger; none when it does not read (core.sh `effect_lines`), an error when a
/// line is not JSON.
pub fn read() -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(path()?).unwrap_or_default();
    json::slurp(&text, "effect.jsonl")
}

/// Appends one line to the ledger, making its folder.
pub fn append(line: &Value) -> Result<(), String> {
    let p = path()?;
    let fail = |e: std::io::Error| format!("{}: {e}", p.display());
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(fail)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(fail)?;
    f.write_all((line.to_json() + "\n").as_bytes())
        .map_err(fail)
}

/// The claim line for `subject` at `at`, its baseline the `value` of `t` ({kpi, value, threshold, bound}).
pub fn claim(subject: &str, t: &Value, at: i64) -> Value {
    Value::obj(vec![
        ("type", Value::Str("claim".into())),
        ("at", Value::Num(at as f64)),
        ("kpi", t.at("kpi").clone()),
        ("subject", Value::Str(subject.into())),
        ("from", t.at("value").clone()),
        ("bound", t.at("bound").clone()),
        ("threshold", t.at("threshold").clone()),
    ])
}

/// The live claims: the newest line of each subject and KPI, when it is a claim, by subject then KPI.
pub fn live(e: &[Value]) -> Vec<Value> {
    let key = |v: &&Value| Value::Arr(vec![v.at("subject").clone(), v.at("kpi").clone()]);
    json::group_by(e.iter().collect(), key)
        .into_iter()
        .filter_map(|g| json::sort_by(g, |v| v.at("at").clone()).pop())
        .filter(|v| v.str_at("type") == "claim")
        .cloned()
        .collect()
}

/// What closed, of the subjects `closes` (improve_closes' lines) names: a row done, dropped or a dup,
/// an item moved to done or cancelled.
fn closed(closes: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for c in closes {
        let a = c.str_at("action");
        if matches!(a, "done" | "dropped" | "dup") {
            out.push(c.at("id").clone());
        }
        if !c.at("item").is_null()
            && ((a == "item-moved" && c.str_at("to") == "done") || a == "item-cancelled")
        {
            out.push(Value::Str(format!("item:{}", c.at("item").text())));
        }
    }
    out
}

/// The live claims whose row or item has not closed: the WIP cap counts only these, as a shipped
/// claim only waits out BENCH_EFFECT_DAYS for its verdict (ar-4768).
pub fn open_live(closes: &[Value], e: &[Value]) -> Vec<Value> {
    let x = closed(closes);
    live(e)
        .into_iter()
        .filter(|c| !x.contains(c.at("subject")))
        .collect()
}

/// The newest verdict on `kpi` as {subject, verdict}, null with none.
pub fn last_verdict(e: &[Value], kpi: &str) -> Value {
    let v: Vec<&Value> = e
        .iter()
        .filter(|v| v.str_at("type") == "verdict" && v.at("kpi").as_str() == Some(kpi))
        .collect();
    json::sort_by(v, |v| v.at("at").clone())
        .pop()
        .map_or(Value::Null, |v| v.fields(&["subject", "verdict"]))
}

/// How far past its threshold a KPI is, relative to the threshold (a zero threshold counts as 1).
pub fn gap(k: &Value) -> f64 {
    let t = k.at("threshold").f();
    let d = if t.abs() == 0.0 { 1.0 } else { t.abs() };
    let v = k.at("7d").f();
    (if k.str_at("bound") == "max" {
        v - t
    } else {
        t - v
    }) / d
}
