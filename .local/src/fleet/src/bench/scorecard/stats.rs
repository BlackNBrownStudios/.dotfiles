//! `fleet-bench stats --json`'s join (plan P148, scorecard.sh bench_stats): each session sampled in
//! the window or merging a PR since a time, its sample row beside its merged PRs' totals. The bash
//! keeps the reads (window_stats, ci_window).

use crate::json::{self, Value};

/// `from_entries`' key: a string as itself, any other value as its JSON.
fn entry_key(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        v => v.to_json(),
    }
}

/// `map(.k // 0) | add`: one value as it is, more summed, none null.
fn add(rows: &[Value], k: &str) -> Value {
    let vs: Vec<Value> = rows
        .iter()
        .map(|r| match r.at(k) {
            v if v.truthy() => v.clone(),
            _ => Value::Num(0.0),
        })
        .collect();
    match vs.as_slice() {
        [] => Value::Null,
        [v] => v.clone(),
        vs => Value::Num(vs.iter().map(Value::f).sum()),
    }
}

/// Each sample row by session, its minute columns dropped.
fn sampled(w: &[Value]) -> Result<Value, String> {
    let mut ws = Value::Obj(Vec::new());
    for r in w {
        let Value::Obj(kv) = r else {
            return Err(format!("cannot delete fields from {}", r.to_json()));
        };
        let gone = ["working_min", "waiting_min", "stalled_min"];
        let kept = kv.iter().filter(|(k, _)| !gone.contains(&k.as_str()));
        ws.put(
            &entry_key(r.at("session_id")),
            Value::Obj(kept.cloned().collect()),
        );
    }
    Ok(ws)
}

/// Each session's merged PRs: how many, their lines, CI runs and reds.
fn merged(c: Vec<Value>) -> Value {
    let mut ci = Value::Obj(Vec::new());
    for g in json::group_by(c, |r| r.at("session_id").clone()) {
        let totals = Value::obj(vec![
            ("prs", json::count(g.len())),
            ("lines_added", add(&g, "additions")),
            ("lines_deleted", add(&g, "deletions")),
            ("ci_runs", add(&g, "ci_runs")),
            ("ci_reds", add(&g, "ci_red")),
        ]);
        ci.put(&entry_key(g[0].at("session_id")), totals);
    }
    ci
}

fn keys(v: &Value) -> Vec<String> {
    match v {
        Value::Obj(kv) => kv.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    }
}

/// bench_stats' rows: one per session in either read, in order of session id.
pub fn bench_stats(w: &[Value], c: Vec<Value>) -> Result<Vec<Value>, String> {
    let (ws, ci) = (sampled(w)?, merged(c));
    let mut ids = keys(&ws);
    ids.extend(keys(&ci));
    ids.sort();
    ids.dedup();
    Ok(ids
        .into_iter()
        .map(|k| {
            let mut row = Value::obj(vec![("session_id", Value::Str(k.clone()))]);
            let s = match ws.at(&k) {
                Value::Obj(kv) => kv.clone(),
                _ => vec![("sampled".into(), Value::Bool(false))],
            };
            for (kk, v) in s {
                row.put(&kk, v);
            }
            row.put("merged", ci.at(&k).clone());
            row
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_stats_joins_samples_and_merges_by_session() {
        let w = json::values(
            r#"{"session_id":"b","target":"t","working_min":3,"sampled":true}
{"session_id":"a","target":"u","stalled_min":1}"#,
        );
        let c = json::values(
            r#"{"session_id":"c","additions":5,"deletions":1,"ci_runs":2,"ci_red":1}
{"session_id":"a","additions":4,"ci_runs":1}
{"session_id":"a","additions":6,"deletions":2,"ci_red":1}"#,
        );
        let out: Vec<String> = bench_stats(&w, c)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            out,
            [
                r#"{"session_id":"a","target":"u","merged":{"prs":2,"lines_added":10,"lines_deleted":2,"ci_runs":1,"ci_reds":1}}"#,
                r#"{"session_id":"b","target":"t","sampled":true,"merged":null}"#,
                r#"{"session_id":"c","sampled":false,"merged":{"prs":1,"lines_added":5,"lines_deleted":1,"ci_runs":2,"ci_reds":1}}"#,
            ]
        );
    }
}
