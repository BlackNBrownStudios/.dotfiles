//! The canary scores as a reader reads them: each score graded, and a run's word. fleet-bench
//! writes the rows (`<bench dir>/canary.jsonl`); its KPIs and dispatch's canary close read them here.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// The `-<yyyy>w<ww>` a canary run slug names, before a `-`, the end or a final newline (jq's `$`;
/// canary_slug).
fn run_week(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    (0..b.len()).find_map(|i| {
        let w = b.get(i + 1..i + 8)?;
        let shape = b[i] == b'-'
            && w[..4].iter().all(u8::is_ascii_digit)
            && w[4] == b'w'
            && w[5..].iter().all(u8::is_ascii_digit);
        let end = match b.get(i + 8) {
            None | Some(b'-') => true,
            Some(b'\n') => i + 9 == b.len(),
            _ => false,
        };
        (shape && end).then(|| &s[i + 1..i + 8])
    })
}

/// The entry's `canary_batch`: the ISO week a score ran in, as its run slug names it, else as its
/// epoch falls.
pub(crate) fn canary_batch(r: &Value) -> String {
    match r.at("run").as_str().and_then(run_week) {
        Some(w) => w.to_string(),
        None => clock::local_iso_week(r.at("epoch").as_f64().unwrap_or(0.0) as i64),
    }
}

/// A canary score row and its pass once graded (the entry's `canary_graded`): null for an
/// instrument fault, a runner not found (rc 127), an oracle that could not run (rc 98), and every
/// run of a batch whose positive control failed on its latest run of a task.
pub(crate) struct Canary {
    pub(crate) row: Value,
    pub(crate) pass: Value,
    /// jq's `instrument: true`: the fault that made it not run
    pub(crate) fault: bool,
}

pub(crate) fn graded(k: Vec<Value>) -> Vec<Canary> {
    let batch: Vec<String> = k.iter().map(canary_batch).collect();
    // max_by keeps the last of the newest
    let mut latest: HashMap<(String, String), usize> = HashMap::new();
    for (i, r) in k.iter().enumerate() {
        if r.at("control") != &Value::Bool(true) || r.at("pass") == &Value::Null {
            continue;
        }
        let g = (batch[i].clone(), r.at("id").to_json());
        let newer = latest
            .get(&g)
            .is_none_or(|&j| json::cmp(r.at("epoch"), k[j].at("epoch")) != Ordering::Less);
        if newer {
            latest.insert(g, i);
        }
    }
    let bad: HashSet<&str> = latest
        .values()
        .filter(|&&j| k[j].at("pass") == &Value::Bool(false))
        .map(|&j| batch[j].as_str())
        .collect();
    let fault: Vec<bool> = k
        .iter()
        .zip(&batch)
        .map(|(r, b)| {
            let rc = r.at("rc");
            rc == &Value::Num(127.0) || rc == &Value::Num(98.0) || bad.contains(b.as_str())
        })
        .collect();
    k.into_iter()
        .zip(fault)
        .map(|(row, f)| Canary {
            pass: if f {
                Value::Null
            } else {
                row.at("pass").clone()
            },
            row,
            fault: f,
        })
        .collect()
}

/// canary verdict's word for `run` (canary_cmd's verdict): its newest graded score as
/// instrument, not-run, pass or fail, with that score; none when it has no score.
pub(crate) fn canary_verdict(k: Vec<Value>, run: &str) -> Option<(&'static str, Canary)> {
    let run = Value::Str(run.into());
    // max_by keeps the last of the newest, as jq's does
    let newest = graded(k)
        .into_iter()
        .filter(|g| g.row.at("run") == &run)
        .max_by(|a, b| json::cmp(a.row.at("epoch"), b.row.at("epoch")))?;
    let word = if newest.fault || newest.row.at("instrument").truthy() {
        "instrument"
    } else if newest.pass == Value::Null {
        "not-run"
    } else if newest.pass.truthy() {
        "pass"
    } else {
        "fail"
    };
    Some((word, newest))
}

/// `canary_verdict` of `run` over the bench store's scores; Err when they cannot be read.
pub(crate) fn scored(run: &str) -> Result<Option<(&'static str, Canary)>, String> {
    let rows = super::stored(&super::bench_dir().join("canary.jsonl"))?;
    Ok(canary_verdict(rows, run))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_week_ends_the_slug_or_comes_before_a_dash_or_a_final_newline() {
        assert_eq!(run_week("canary-2025w01"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01-b"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01\n"), Some("2025w01"));
        assert_eq!(run_week("canary-2025w01\nb"), None);
        assert_eq!(run_week("canary-2025w012"), None);
        assert_eq!(run_week("x-25w01-2025w02"), Some("2025w02"));
    }
}
