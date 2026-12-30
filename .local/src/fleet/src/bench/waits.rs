//! fleet-bench waits' report (flow_verbs.rs's waits verb, plan P145 and P245): how long
//! a burst's jobs waited for a runner, per run and runner kind. The verb reads the job archive and
//! the run ledger; this is the report that joins them.

use super::pipeline::epoch;
use super::vals::{add, cnt, entry_key, s};
use fleet_base::json::{self, or_dash, Value};
use std::collections::{BTreeSet, HashMap};

/// jq's `max` over values: the last largest in jq order, null of none.
fn max_of<'a>(vs: impl Iterator<Item = &'a Value>) -> Value {
    vs.fold(None, |m: Option<&Value>, v| match m {
        Some(m) if json::cmp(v, m).is_lt() => Some(m),
        _ => Some(v),
    })
    .cloned()
    .unwrap_or(Value::Null)
}

/// One kind's jobs of a run: taken by a runner, still queued, cancelled before any runner, and
/// the longest wait (none when no wait is counted).
fn kind(js: &[&Value], to: i64) -> Value {
    let ran = |j: &&&Value| j.at("runner_name") != &Value::Null;
    let queued = |j: &&&Value| !ran(j) && j.at("conclusion") == &Value::Null;
    let unrun = |j: &&&Value| !ran(j) && j.at("conclusion").as_str() == Some("cancelled");
    let waits = js
        .iter()
        .filter(|j| ran(j) && j.at("started_at") != &Value::Null)
        .filter_map(|j| Some(epoch(j.at("started_at"))? - epoch(j.at("created_at"))?))
        .chain(
            js.iter()
                .filter(queued)
                .filter_map(|j| Some(to - epoch(j.at("created_at"))?)),
        );
    let max = waits.filter(|w| *w >= 0).max();
    Value::obj(vec![
        ("n", cnt(js.iter().filter(ran).count())),
        ("queued", cnt(js.iter().filter(queued).count())),
        ("unrun", cnt(js.iter().filter(unrun).count())),
        ("max", fleet_base::json::num_or_null(max.map(|m| m as f64))),
    ])
}

/// The run ledger's branch by run id, a repeated id taking its last line.
fn branches(runs: &Value) -> HashMap<String, &Value> {
    runs.items()
        .iter()
        .map(|r| (r.at("id").text(), r.at("branch")))
        .collect()
}

/// One run's row, its jobs named `job*` split by runner kind; none when it has no such job.
fn run_row(r: &Value, br: &HashMap<String, &Value>, job: &str, to: i64) -> Option<Value> {
    let js: Vec<&Value> = r
        .at("jobs")
        .items()
        .iter()
        .filter(|j| j.at("name").as_str().is_some_and(|n| n.starts_with(job)))
        .collect();
    if js.is_empty() {
        return None;
    }
    let branch = br
        .get(&r.at("run_id").text())
        .filter(|b| b.truthy())
        .map_or_else(|| s("-"), |b| (*b).clone());
    let kinds = json::group_by(js, |j| j.at("kind").clone())
        .into_iter()
        .map(|g| (entry_key(g[0].at("kind")), kind(&g, to)))
        .collect();
    Some(Value::obj(vec![
        ("run", r.at("run_id").clone()),
        ("attempt", r.at("attempt").clone()),
        ("created", r.at("created_at").clone()),
        ("branch", branch),
        ("kinds", Value::Obj(kinds)),
    ]))
}

/// Each runner kind over the runs, by name: the runs it ran in, the median and top of their
/// longest waits, and the unrun and queued jobs added up.
fn kinds_sum(rows: &[Value]) -> Vec<(String, Value)> {
    let keys: BTreeSet<String> = rows
        .iter()
        .flat_map(|r| match r.at("kinds") {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        })
        .collect();
    keys.into_iter()
        .map(|k| {
            let ks: Vec<&Value> = rows
                .iter()
                .map(|r| r.at("kinds").at(&k))
                .filter(|v| **v != Value::Null)
                .collect();
            let maxes: Vec<&Value> = ks
                .iter()
                .map(|v| v.at("max"))
                .filter(|m| m.truthy())
                .collect();
            let top = max_of(maxes.iter().copied());
            let v = Value::obj(vec![
                ("runs", cnt(ks.len())),
                ("median", json::median(maxes)),
                ("max", top),
                ("unrun", add(ks.iter().map(|v| v.at("unrun")))),
                ("queued", add(ks.iter().map(|v| v.at("queued")))),
            ]);
            (k, v)
        })
        .collect()
}

/// The waits document: `{repo, job, skipped, runs, kinds}` over the job archive's runs (`jobs`,
/// its first value) created by `to`, their jobs named `job*`, each run's branch from the run
/// ledger (`runs`). A Forgejo run is skipped and counted, as its jobs never name a runner.
pub fn waits(jobs: &Value, runs: &Value, to: i64, job: &str, repo: &str) -> Value {
    let br = branches(runs);
    let github = s("github");
    let gh = |r: &&Value| r.or("forge", &github) == &github;
    let skipped = jobs.items().iter().filter(|r| !gh(r)).count();
    let rows: Vec<Value> = jobs
        .items()
        .iter()
        .filter(|r| gh(r) && epoch(r.at("created_at")).is_none_or(|e| e <= to))
        .filter_map(|r| run_row(r, &br, job, to))
        .collect();
    let sum = kinds_sum(&rows);
    Value::obj(vec![
        ("repo", s(repo)),
        ("job", s(job)),
        ("skipped", cnt(skipped)),
        ("runs", Value::Arr(rows)),
        ("kinds", Value::Obj(sum)),
    ])
}

/// The unrun and still-queued counts a kind's line ends with, when there are any.
fn tail(v: &Value) -> String {
    let mut t = String::new();
    if v.at("unrun").f() > 0.0 {
        t += &format!(", {} unrun", v.at("unrun").text());
    }
    if v.at("queued").f() > 0.0 {
        t += &format!(", {} still queued", v.at("queued").text());
    }
    t
}

/// The waits text: the header, a line per run, a line per runner kind.
pub fn waits_text(d: &Value) -> String {
    let runs = d.at("runs").items();
    let mut out = format!(
        "{}, jobs \"{}*\", {} runs",
        d.at("repo").text(),
        d.at("job").text(),
        runs.len()
    );
    if d.at("skipped").f() > 0.0 {
        out += &format!(
            ", {} Forgejo runs skipped (their jobs carry no runner)",
            d.at("skipped").text()
        );
    }
    out.push('\n');
    let one = Value::Num(1.0);
    for r in runs {
        let attempt = r.at("attempt");
        let att = if json::cmp(if attempt.truthy() { attempt } else { &one }, &one).is_gt() {
            format!("/{}", attempt.text())
        } else {
            String::new()
        };
        let kinds: Vec<String> = match r.at("kinds") {
            Value::Obj(kv) => kv
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{k} {} max {} s{}",
                        v.at("n").text(),
                        or_dash(v.at("max")),
                        tail(v)
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        out += &format!(
            "{}{att} {} {}: {}\n",
            r.at("run").text(),
            r.at("created").text(),
            r.at("branch").text(),
            kinds.join("; ")
        );
    }
    if let Value::Obj(kv) = d.at("kinds") {
        for (k, v) in kv {
            out += &format!(
                "{k}: {} runs, longest wait per run median {} s, max {} s{}\n",
                v.at("runs").text(),
                or_dash(v.at("median")),
                or_dash(v.at("max")),
                tail(v)
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_counts_each_kind_and_skips_forgejo_runs() {
        let jobs = json::parse(
            r#"[{"run_id":1,"attempt":2,"created_at":"2026-12-19T10:00:00Z","jobs":[
                 {"name":"test (1)","kind":"big","runner_name":"r1","created_at":"2026-12-19T10:00:00Z","started_at":"2026-12-19T10:01:40Z","conclusion":"success"},
                 {"name":"test (2)","kind":"big","runner_name":null,"created_at":"2026-12-19T10:00:00Z","conclusion":null},
                 {"name":"test (3)","kind":"small","runner_name":null,"created_at":"2026-12-19T10:00:00Z","conclusion":"cancelled"},
                 {"name":"lint","kind":"small","runner_name":"r2","created_at":"2026-12-19T10:00:00Z","started_at":"2026-12-19T10:00:05Z"}]},
               {"run_id":2,"forge":"forgejo","created_at":"2026-12-19T10:00:00Z","jobs":[{"name":"test","kind":"x"}]},
               {"run_id":3,"created_at":"2026-12-19T12:00:00Z","jobs":[{"name":"test","kind":"big"}]}]"#,
        )
        .unwrap();
        let runs = json::parse(r#"[{"id":1,"branch":"feat"},{"id":3,"branch":null}]"#).unwrap();
        let to = fleet_base::clock::epoch("2026-12-19T10:05:00").unwrap();
        let d = waits(&jobs, &runs, to, "test", "o/r");
        assert_eq!(
            d.to_json(),
            r#"{"repo":"o/r","job":"test","skipped":1,"runs":[{"run":1,"attempt":2,"created":"2026-12-19T10:00:00Z","branch":"feat","kinds":{"big":{"n":1,"queued":1,"unrun":0,"max":300},"small":{"n":0,"queued":0,"unrun":1,"max":null}}}],"kinds":{"big":{"runs":1,"median":300,"max":300,"unrun":0,"queued":1},"small":{"runs":1,"median":null,"max":null,"unrun":1,"queued":0}}}"#
        );
        assert_eq!(
            waits_text(&d),
            "o/r, jobs \"test*\", 1 runs, 1 Forgejo runs skipped (their jobs carry no runner)\n\
             1/2 2026-12-19T10:00:00Z feat: big 1 max 300 s, 1 still queued; small 0 max - s, 1 unrun\n\
             big: 1 runs, longest wait per run median 300 s, max 300 s, 1 still queued\n\
             small: 1 runs, longest wait per run median - s, max - s, 1 unrun\n"
        );
    }
}
