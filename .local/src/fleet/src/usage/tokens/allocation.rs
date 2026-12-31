//! Allocate reported session dollars across the recorded tool and skill weights.

use fleet_base::json::Value;
use std::collections::BTreeMap;

type Weights = BTreeMap<String, BTreeMap<String, f64>>;

pub(super) fn rounded(n: f64, digits: usize) -> Value {
    // Formatting rounds the binary float as Python's round does, including halfway ties.
    let text = format!("{n:.digits$}");
    let value = text.parse::<f64>().unwrap_or(n);
    let mut text = value.to_string();
    if !text.contains(['.', 'e', 'E']) {
        text.push_str(".0");
    }
    Value::Lit(value, text.into())
}

pub(super) fn usage(r: &Value) -> Value {
    Value::obj(vec![
        ("responses", Value::Num(r.at("turns").f())),
        (
            "context",
            Value::Num(
                r.at("input_tokens").f()
                    + r.at("cache_creation_input_tokens").f()
                    + r.at("cache_read_input_tokens").f(),
            ),
        ),
        ("output", Value::Num(r.at("output_tokens").f())),
        ("tool_chars", Value::Num(r.at("chars").f())),
        (
            "carried_tokens",
            Value::Num((r.at("carried").f() / 4.0).floor()),
        ),
    ])
}

fn split_cost(costs: &Value, per: &Weights) -> (BTreeMap<String, f64>, Value) {
    let mut allocated = BTreeMap::new();
    let mut unallocated = costs.at("total").at("unattributed").f();
    let sessions: BTreeMap<_, _> = costs
        .at("by_session")
        .items()
        .iter()
        .map(|r| (r.at("sid").text(), r.at("usd").f()))
        .collect();
    for (session, cost) in sessions {
        let weights = per.get(&session);
        let whole: f64 = weights.map(|w| w.values().sum()).unwrap_or(0.0);
        if whole == 0.0 {
            unallocated += cost;
        } else if let Some(weights) = weights {
            for (name, weight) in weights {
                *allocated.entry(name.clone()).or_insert(0.0) += cost * weight / whole;
            }
        }
    }
    (allocated, rounded(unallocated, 4))
}

fn attach_cost(rows: &mut [(String, Value)], costs: &Value, weights: &Weights) -> Value {
    let (allocated, remainder) = split_cost(costs, weights);
    for (name, row) in rows {
        let cost = if costs.len() == 0.0 {
            Value::Null
        } else {
            rounded(*allocated.get(name).unwrap_or(&0.0), 4)
        };
        row.put("allocated_cost_usd", cost);
    }
    if costs.len() == 0.0 {
        Value::Null
    } else {
        remainder
    }
}

fn add(row: &mut Value, key: &str, n: f64) {
    row.put(key, Value::Num(row.at(key).f() + n));
}

fn row_for<'a>(
    kind: &str,
    fields: &[&str],
    rows: &'a mut Vec<(String, Value)>,
    name: &str,
) -> &'a mut Value {
    let pos = rows.iter().position(|(n, _)| n == name).unwrap_or_else(|| {
        let mut initial = Value::obj(vec![(kind, Value::Str(name.into()))]);
        for field in fields {
            initial.put(field, Value::Num(0.0));
        }
        rows.push((name.to_string(), initial));
        rows.len() - 1
    });
    &mut rows[pos].1
}

fn keyed_rows(input: &[Value]) -> impl Iterator<Item = (String, String, &Value)> {
    input.iter().filter_map(|row| {
        let [session, name] = row.at("key").items() else {
            return None;
        };
        Some((session.text(), name.text(), row))
    })
}

pub(super) fn tools(input: &[Value], costs: &Value) -> (Value, Value) {
    let mut rows = Vec::new();
    let mut weights = Weights::new();
    for (session, name, r) in keyed_rows(input) {
        let row = row_for(
            "tool",
            &["calls", "chars", "carried_tokens", "ms", "timed"],
            &mut rows,
            &name,
        );
        for (key, source) in [
            ("calls", "calls"),
            ("chars", "chars"),
            ("ms", "ms_total"),
            ("timed", "timed"),
            ("carried_tokens", "carried"),
        ] {
            add(row, key, r.at(source).f());
        }
        *weights.entry(session).or_default().entry(name).or_default() += r.at("carried").f();
    }
    let unallocated = attach_cost(&mut rows, costs, &weights);
    for (_, row) in &mut rows {
        row.put(
            "carried_tokens",
            Value::Num((row.at("carried_tokens").f() / 4.0).floor()),
        );
    }
    rows.sort_by(|a, b| b.1.at("chars").f().total_cmp(&a.1.at("chars").f()));
    (
        Value::Arr(rows.into_iter().map(|(_, r)| r).collect()),
        unallocated,
    )
}

pub(super) fn skills(input: &[Value], costs: &Value) -> (Value, Value) {
    let mut rows = Vec::new();
    let mut weights = Weights::new();
    for (session, name, r) in keyed_rows(input) {
        let row = row_for(
            "skill",
            &["spans", "sessions", "responses", "context", "output"],
            &mut rows,
            &name,
        );
        let u = usage(r);
        add(row, "spans", r.at("spans").f());
        add(row, "sessions", 1.0);
        for k in ["responses", "context", "output"] {
            add(row, k, u.at(k).f());
        }
        // Relative list-price weights allocate the reported cost; they never estimate dollars.
        let weight = r.at("input_tokens").f()
            + 1.25 * r.at("cache_creation_input_tokens").f()
            + 0.1 * r.at("cache_read_input_tokens").f()
            + 5.0 * r.at("output_tokens").f();
        weights.entry(session).or_default().insert(name, weight);
    }
    let unallocated = attach_cost(&mut rows, costs, &weights);
    rows.sort_by(|a, b| {
        b.1.at("allocated_cost_usd")
            .f()
            .total_cmp(&a.1.at("allocated_cost_usd").f())
            .then_with(|| b.1.at("context").f().total_cmp(&a.1.at("context").f()))
    });
    (
        Value::Arr(rows.into_iter().map(|(_, r)| r).collect()),
        unallocated,
    )
}

fn cut(r: &Value, key: &str, name: Value) -> Value {
    Value::obj(vec![
        (key, name),
        ("calls", r.at("calls").clone()),
        ("chars", r.at("chars").clone()),
        (
            "carried_tokens",
            Value::Num((r.at("carried").f() / 4.0).floor()),
        ),
        ("ms", Value::Num(r.at("ms_total").f())),
        ("timed", Value::Num(r.at("timed").f())),
    ])
}

pub(super) fn commands(rows: &[Value]) -> Value {
    Value::Arr(
        rows.iter()
            .take(50)
            .map(|r| cut(r, "head", r.at("key").clone()))
            .collect(),
    )
}

pub(super) fn filetypes(rows: &[Value]) -> Value {
    let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for r in rows {
        let key = r.at("key").items();
        if key.len() == 2 {
            grouped
                .entry(key[0].text())
                .or_default()
                .push(cut(r, "filetype", key[1].clone()));
        }
    }
    Value::Obj(
        grouped
            .into_iter()
            .map(|(tool, mut rs)| {
                rs.sort_by(|a, b| b.at("chars").f().total_cmp(&a.at("chars").f()));
                rs.truncate(20);
                (tool, Value::Arr(rs))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    #[test]
    fn costs_are_conserved_and_sessions_without_weight_stay_unallocated() {
        let rows = parse(r#"[{"key":["a","Bash"],"calls":1,"chars":8,"carried":300},{"key":["a","Read"],"calls":1,"chars":4,"carried":100},{"key":["b","Read"],"carried":0}]"#).unwrap();
        let costs = parse(r#"{"total":{"unattributed":1},"by_session":[{"sid":"a","usd":8},{"sid":"b","usd":2}]}"#).unwrap();
        let (got, rest) = tools(rows.items(), &costs);
        assert_eq!(got.items()[0].at("allocated_cost_usd").to_json(), "6.0");
        assert_eq!(got.items()[1].at("allocated_cost_usd").to_json(), "2.0");
        assert_eq!(rest.to_json(), "3.0");
        assert_eq!(tools(rows.items(), &Value::Null).1, Value::Null);
    }

    #[test]
    fn skill_weight_uses_all_response_token_kinds() {
        let rows = parse(r#"[{"key":["a","one"],"turns":1,"cache_read_input_tokens":1000,"output_tokens":20},{"key":["a","two"],"turns":2,"input_tokens":50,"cache_read_input_tokens":500}]"#).unwrap();
        let costs =
            parse(r#"{"total":{"unattributed":0},"by_session":[{"sid":"a","usd":9}]}"#).unwrap();
        let (got, rest) = skills(rows.items(), &costs);
        assert_eq!(got.items()[0].at("allocated_cost_usd").f(), 6.0);
        assert_eq!(got.items()[1].at("allocated_cost_usd").f(), 3.0);
        assert_eq!(rest.f(), 0.0);
    }
}
