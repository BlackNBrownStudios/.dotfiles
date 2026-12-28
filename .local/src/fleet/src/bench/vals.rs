//! The small value helpers fleet-bench's readers share, each the Rust of one jq idiom the bash
//! libs spelled inline. A reader imports what it uses from here and defines none of them again.
//! An object literal and `. + {k: v}` are `Value::obj` and `Value::put` (json.rs).

use crate::clock;
use crate::json::{self, Value};
use std::path::Path;

/// `.[]`: the items of an array or the values of an object; anything else has none.
pub(crate) fn items(v: &Value) -> Option<Vec<&Value>> {
    match v {
        Value::Arr(a) => Some(a.iter().collect()),
        Value::Obj(kv) => Some(kv.iter().map(|(_, v)| v).collect()),
        _ => None,
    }
}

/// `.[]`, failing on a value with no items as jq does.
pub(crate) fn each(v: &Value) -> Result<Vec<&Value>, String> {
    items(v).ok_or_else(|| format!("cannot iterate over {}", v.to_json()))
}

/// jq's `ep` (fleet-bench's JQ_LIB, a queue time): null or "" is no time, a string its epoch (none
/// when it is not a date), anything else an error.
pub(crate) fn ep(v: &Value) -> Result<Option<i64>, String> {
    match v {
        Value::Null => Ok(None),
        Value::Str(s) if s.is_empty() => Ok(None),
        Value::Str(s) => Ok(clock::jq_epoch(s)),
        _ => Err(format!("{} is not a time", v.to_json())),
    }
}

/// A number value.
pub(crate) fn n(x: f64) -> Value {
    Value::Num(x)
}

/// A count as a number value (`n` takes a float).
pub(crate) fn cnt(x: usize) -> Value {
    Value::Num(x as f64)
}

/// A string value.
pub(crate) fn s(t: &str) -> Value {
    Value::Str(t.into())
}

/// jq's `from_entries` key: a string as it is, any other value as its JSON.
pub(crate) fn entry_key(v: &Value) -> String {
    match v {
        Value::Str(k) => k.clone(),
        v => v.to_json(),
    }
}

/// A string field of a row or item, else "" (`.k // ""` on null or absent).
pub(crate) fn str_or_empty<'a>(v: &'a Value, k: &str) -> &'a str {
    v.at(k).as_str().unwrap_or("")
}

/// A number, or null for none.
pub(crate) fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Null, Value::Num)
}

/// One decimal, a half away from zero as jq's `round`.
pub(crate) fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Two decimals, a half away from zero as jq's `round`.
pub(crate) fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// jq's `add`: null is its identity, so none or only nulls add to null, and one number keeps its text.
pub(crate) fn add<'a>(vs: impl IntoIterator<Item = &'a Value>) -> Value {
    vs.into_iter()
        .fold(Value::Null, |a, v| match (a.as_f64(), v.as_f64()) {
            (_, None) => a,
            (None, Some(_)) => v.clone(),
            (Some(x), Some(y)) => Value::Num(x + y),
        })
}

/// core.sh's kv_json: jq's `from_entries` over the `key=value` lines, the text after a second `=` dropped;
/// a value jq's `tonumber` refuses is null, and a repeated key keeps its place and takes the last.
pub(crate) fn kv_json(text: &str) -> Value {
    let mut out = Value::Obj(Vec::new());
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let mut f = line.split('=');
        let key = f.next().unwrap_or_default();
        let v = f.next().and_then(json::tonumber).unwrap_or(Value::Null);
        out.put(key, v);
    }
    out
}

/// What the last `key=` line of `text` gives `key`.
pub(crate) fn kv_text<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    (text.split('\n').rev()).find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

/// The bars of the kpi-thresholds file `file`, its one home: each bare `name=value` line (a name of
/// a-z, 0-9 and _), comments and anything else left out; nothing for an unreadable file.
pub(crate) fn bars(file: &Path) -> String {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let named = |k: &str| {
        !k.is_empty()
            && k.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    text.split('\n')
        .filter(|l| l.split_once('=').is_some_and(|(k, _)| named(k)))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The value of the last `key=` line, when it is a plain decimal
/// (`^[0-9]+(\.[0-9]+)?$`); none when the key is unset or its value is anything else.
pub(crate) fn kv_last<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let v = kv_text(text, key)?;
    let (whole, frac) = v.split_once('.').unwrap_or((v, "0"));
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    (digits(whole) && digits(frac)).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kv_json_matches_jq() {
        let got = kv_json("a=1\n\nb=x\nc\na=2.50\nd=3=4\ne=\n");
        assert_eq!(
            got.to_pretty(),
            "{\n  \"a\": 2.50,\n  \"b\": null,\n  \"c\": null,\n  \"d\": 3,\n  \"e\": null\n}"
        );
        assert_eq!(kv_json("").to_pretty(), "{}");
    }

    #[test]
    fn bars_are_the_named_lines_as_written() {
        let dir = std::env::temp_dir().join(format!("vals-bars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("kpi-thresholds");
        std::fs::write(
            &f,
            "# a=1 comment\ncost_per_pr_max=4.0\nBad=2\n=3\nno_value\nfinding_x_max=5\n",
        )
        .unwrap();
        assert_eq!(bars(&f), "cost_per_pr_max=4.0\nfinding_x_max=5\n");
        assert_eq!(bars(&dir.join("none")), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kv_last_takes_the_last_plain_number() {
        let t = "a_max=3\nb_max=2.5\na_max=4\nab_max=9\nc_max=1.\nd_max=x\n";
        assert_eq!(kv_last(t, "a_max"), Some("4"));
        assert_eq!(kv_last(t, "b_max"), Some("2.5"));
        assert_eq!(kv_last(t, "c_max"), None);
        assert_eq!(kv_last(t, "d_max"), None);
        assert_eq!(kv_last(t, "e_max"), None);
        assert_eq!(kv_last("a_max=5\na_max=no\n", "a_max"), None);
    }
}
