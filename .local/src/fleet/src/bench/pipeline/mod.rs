//! fleet-bench's pipeline snapshot (`fleet-bench store pipeline-json`): the stage registry check,
//! the 24h flow over the ingest record, the intake runner's passes, and each step and stage with
//! its gates and promote counts, computed over what chain.sh's `pipeline_json` gathers. The
//! field rules are documented at `pipeline_json` in chain.sh; this module keeps jq's order of
//! values, `//`, `group_by`'s stable sort and `max_by`'s last maximum.

mod gates;
mod ingest;
mod load;
mod snapshot;
mod steps;

pub use load::{json, Sources};

use crate::json::{self, Value};
use std::cmp::Ordering;

fn obj(kv: Vec<(&str, Value)>) -> Value {
    Value::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn num(x: f64) -> Value {
    Value::Num(x)
}

fn st(x: &str) -> Value {
    Value::Str(x.to_string())
}

fn or_null(x: Option<f64>) -> Value {
    x.map_or(Value::Null, Value::Num)
}

/// jq's `. + {k: v}` on an object.
fn put(o: &mut Value, k: &str, v: Value) {
    if let Value::Obj(kv) = o {
        match kv.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = v,
            None => kv.push((k.to_string(), v)),
        }
    }
}

/// fmt.sh's `epoch` (live.rs) on a value: None for null or a non-string.
fn epoch(v: &Value) -> Option<i64> {
    v.as_str().and_then(super::live::epoch)
}

/// The whole minutes from `e` to `t`.
fn mins(t: i64, e: f64) -> f64 {
    ((t as f64 - e) / 60.0).floor()
}

/// Minutes as 2d3h, 1h04m or 9m.
fn mdur(x: f64) -> String {
    let m = x.floor();
    if m >= 1440.0 {
        let m = m as i64;
        format!("{}d{}h", m / 1440, m % 1440 / 60)
    } else if m >= 60.0 {
        let m = m as i64;
        format!("{}h{:02}m", m / 60, m % 60)
    } else {
        format!("{}m", json::num(m))
    }
}

/// Each value with its count, most first then by value (jq's `group_by(.)` then `sort_by(-n, .)`).
fn counted(mut xs: Vec<Value>) -> Vec<(Value, usize)> {
    xs.sort_by(json::cmp);
    let mut groups: Vec<(Value, usize)> = Vec::new();
    for x in xs {
        match groups.last_mut() {
            Some((r, n)) if json::cmp(r, &x) == Ordering::Equal => *n += 1,
            _ => groups.push((x, 1)),
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| json::cmp(&a.0, &b.0)));
    groups
}

/// The entry's `tally`: each value counted, most first then by value, the top 3 as {reason, n}.
fn tally(xs: Vec<Value>) -> Value {
    Value::Arr(
        counted(xs)
            .into_iter()
            .take(3)
            .map(|(r, n)| obj(vec![("reason", r), ("n", num(n as f64))]))
            .collect(),
    )
}

/// pipeline_json's `pct($p)`: the value at rank ceil(n * p / 100), at least the first.
fn pct_rank(xs: &[f64], p: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    let i = ((v.len() as f64 * p / 100.0).ceil()).max(1.0) as usize - 1;
    num(v[i])
}

/// The entry's `pct($q)`: the value at index floor((n - 1) * q).
fn pct_index(xs: &[f64], q: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    num(v[((v.len() - 1) as f64 * q).floor() as usize])
}

fn max_of(xs: &[f64]) -> Value {
    or_null(xs.iter().copied().reduce(f64::max))
}

/// jq's `gsub("[0-9]+"; "N")`.
fn digits_n(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !run {
                out.push('N');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_takes_the_offset_after_the_seconds() {
        let e = |s: &str| epoch(&Value::Str(s.into()));
        assert_eq!(e("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(e("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(e("1970-01-01T00:00:00.123-0130"), Some(5400));
        assert_eq!(e("1970-01-01T00:00:00"), Some(0));
        assert_eq!(e("1970-1-1T0:0:0.12345Z"), None);
        assert_eq!(e(""), None);
        assert_eq!(epoch(&Value::Null), None);
    }

    #[test]
    fn mdur_and_tally_read_as_the_entry_wrote_them() {
        assert_eq!(mdur(9.7), "9m");
        assert_eq!(mdur(64.0), "1h04m");
        assert_eq!(mdur(3060.0), "2d3h");
        let t = tally(["b", "a", "b", "c", "d"].iter().map(|s| st(s)).collect());
        assert_eq!(
            t.to_json(),
            r#"[{"reason":"b","n":2},{"reason":"a","n":1},{"reason":"c","n":1}]"#
        );
    }
}
