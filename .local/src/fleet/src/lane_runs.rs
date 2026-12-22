//! lib/lane-runs.jq's fold of a run log, shared by fleet-bench and fleet-dispatch.

use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// lib/lane-runs.jq's `lane_runs` over a run log's text: one row per run id, the newest `rated`
/// stamp winning, then a rated row over an unrated one, then the later line; a run keeps the place
/// of its first line. A line that is no JSON object with an id and a ts (a torn append) is skipped.
pub fn lane_runs(log: &str) -> Vec<Value> {
    fold_runs(log, false)
}

/// `lane_runs` as the jq has it: a row with no id is a run of its own, not a torn append.
pub fn lane_runs_each(log: &str) -> Vec<Value> {
    fold_runs(log, true)
}

fn fold_runs(log: &str, own_id_less: bool) -> Vec<Value> {
    let rows: Vec<Value> = log
        .lines()
        .filter_map(json::parse)
        .filter(|v| {
            matches!(v, Value::Obj(_))
                && (own_id_less || v.at("id").truthy())
                && v.at("ts").truthy()
        })
        .collect();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let id = r.at("id");
        let key = match id.as_f64() {
            _ if !id.truthy() => format!("row{i}"),
            Some(n) => format!("n{}", json::num(n)),
            None => id.to_json(),
        };
        let g = *at.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    let empty = Value::Str("".into());
    let rank = |i: usize| {
        let r = &rows[i];
        Value::Arr(vec![
            r.or("rated", &empty).clone(),
            Value::Bool(!matches!(r.at("outcome"), Value::Null)),
            Value::Num(i as f64),
        ])
    };
    let mut best: Vec<(usize, usize)> = groups
        .iter()
        .map(|g| {
            let top = g
                .iter()
                .copied()
                .max_by(|&a, &b| json::cmp(&rank(a), &rank(b)))
                .unwrap_or(g[0]);
            (g[0], top)
        })
        .collect();
    best.sort();
    best.into_iter().map(|(_, i)| rows[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = concat!(
        r#"{"id":"a","ts":"1"}"#,
        "\n",
        r#"{"ts":"2","ran":"x"}"#,
        "\n",
        r#"{"ts":"3","ran":"y"}"#,
        "\n",
        r#"{"id":"a","ts":"4","outcome":"ok"}"#,
        "\n",
        "{torn"
    );

    #[test]
    fn lane_runs_drops_an_id_less_row_and_each_keeps_it_as_a_run_of_its_own() {
        assert_eq!(lane_runs(LOG).len(), 1);
        let each = lane_runs_each(LOG);
        assert_eq!(each.len(), 3);
        assert_eq!(each[0].at("ts").to_json(), r#""4""#);
    }
}
