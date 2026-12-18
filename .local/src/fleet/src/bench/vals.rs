//! The small value helpers fleet-bench's readers share, each the Rust of one jq idiom the bash
//! libs spelled inline. A reader imports what it uses from here and defines none of them again.
//! An object literal and `. + {k: v}` are `Value::obj` and `Value::put` (json.rs).

use crate::clock;
use crate::json::Value;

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
