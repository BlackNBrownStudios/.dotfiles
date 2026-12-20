//! The judge's inputs: the conf's schema held to the rows asked about, the names a verdict's
//! `capability` may take, and the rows a reply left out. The twins of verdicts.sh's `judge_schema`,
//! `capability_names` and `judge_missing`.

use crate::json::{self, Value};

/// jq's `a + b` where `b` is an object: null is `b`, an object takes each key of `b`.
fn plus(a: Value, b: Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Null, b) => Ok(b),
        (Value::Obj(kv), Value::Obj(extra)) => {
            let mut a = Value::Obj(kv);
            for (k, v) in extra {
                a.put(&k, v);
            }
            Ok(a)
        }
        (a, _) => Err(format!("{} cannot be added to an object", a.to_json())),
    }
}

/// `path |= (. + extra)`: a missing step of the path is made, a step that is no object is an error.
fn extend(v: &mut Value, path: &[&str], extra: Value) -> Result<(), String> {
    let Some((key, rest)) = path.split_first() else {
        let old = std::mem::replace(v, Value::Null);
        *v = plus(old, extra)?;
        return Ok(());
    };
    match v {
        Value::Null => *v = Value::Obj(vec![]),
        Value::Obj(_) => {}
        other => return Err(format!("cannot index {} with {key:?}", other.to_json())),
    }
    if let Value::Obj(kv) = v {
        if !kv.iter().any(|(k, _)| k == key) {
            kv.push((key.to_string(), Value::Null));
        }
        let slot = kv.iter_mut().rev().find(|(k, _)| k == key).map(|(_, x)| x);
        return extend(slot.ok_or("no slot")?, rest, extra);
    }
    Ok(())
}

/// `.a.b.c` read where it may be missing: null for a null step, an error for a step that is no object.
fn dig<'a>(v: &'a Value, path: &[&str]) -> Result<&'a Value, String> {
    let mut cur = v;
    for key in path {
        match cur {
            Value::Null => return Ok(&Value::Null),
            Value::Obj(_) => cur = cur.at(key),
            other => return Err(format!("cannot index {} with {key:?}", other.to_json())),
        }
    }
    Ok(cur)
}

/// The schema `schema` held to `n` verdicts, each `rule` one of `rules` and each `capability` one of
/// `caps`.
pub fn schema(schema: &str, n: Value, rules: &Value, caps: Value) -> Result<String, String> {
    let mut v = json::parse(schema).ok_or("the schema is not one JSON value")?;
    let size = Value::obj(vec![("minItems", n.clone()), ("maxItems", n)]);
    extend(&mut v, &["properties", "verdicts"], size)?;
    if rules.len() > 0.0 {
        let e = Value::obj(vec![("enum", rules.clone())]);
        extend(
            &mut v,
            &["properties", "verdicts", "items", "properties", "rule"],
            e,
        )?;
    }
    let cap = [
        "properties",
        "verdicts",
        "items",
        "properties",
        "capability",
    ];
    if dig(&v, &cap)?.truthy() {
        extend(&mut v, &cap, Value::obj(vec![("enum", caps)]))?;
    }
    Ok(v.to_pretty())
}

/// The JSON array a verdict's `capability` is one of: empty, then each distinct name of `keys`
/// (lines) and `classes`, in byte order.
pub fn capability_names(keys: &str, classes: &[String]) -> String {
    let mut names: Vec<&str> = keys
        .split('\n')
        .chain(classes.iter().map(String::as_str))
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_unstable();
    names.dedup();
    let all = std::iter::once("")
        .chain(names)
        .map(|n| Value::Str(n.to_string()))
        .collect();
    Value::Arr(all).to_json()
}

/// What names a row: `[.project, .owner, .key] | tostring`.
fn key(row: &Value) -> String {
    Value::Arr(vec![
        row.at("project").clone(),
        row.at("owner").clone(),
        row.at("key").clone(),
    ])
    .to_json()
}

/// Each of `rows` (a JSON stream) that no line of `got` (a JSON stream of verdicts) names, as compact lines.
pub fn missing(rows: &str, got: &str) -> Vec<String> {
    let seen: Vec<String> = json::values(got).iter().map(key).collect();
    json::values(rows)
        .iter()
        .filter(|r| !seen.contains(&key(r)))
        .map(Value::to_json)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    const SCHEMA: &str = r#"{"type":"object","properties":{"verdicts":{"type":"array","items":{"type":"object","properties":{"rule":{"type":"string"},"capability":{"type":"string"}}}}}}"#;

    #[test]
    fn the_schema_is_held_to_n_verdicts_and_the_names_of_the_rules_and_capabilities() {
        let got = j(&schema(SCHEMA, j("3"), &j(r#"["a","b (c)"]"#), j(r#"["","pay"]"#)).unwrap());
        let v = got.at("properties").at("verdicts");
        assert_eq!(v.at("minItems").to_json(), "3");
        assert_eq!(v.at("maxItems").to_json(), "3");
        let p = v.at("items").at("properties");
        assert_eq!(
            p.at("rule").to_json(),
            r#"{"type":"string","enum":["a","b (c)"]}"#
        );
        assert_eq!(p.at("capability").at("enum").to_json(), r#"["","pay"]"#);
        // keys keep the place they had; the new ones go last
        assert!(v.to_json().find("\"type\"") < v.to_json().find("minItems"));
    }

    #[test]
    fn no_rules_and_no_capability_property_leave_those_parts_alone() {
        let bare = r#"{"properties":{"verdicts":{"items":{"properties":{"rule":{}}}}}}"#;
        let got = j(&schema(bare, j("1"), &j("[]"), j(r#"[""]"#)).unwrap());
        let p = got
            .at("properties")
            .at("verdicts")
            .at("items")
            .at("properties");
        assert_eq!(p.to_json(), r#"{"rule":{}}"#);
        // NEGATIVE CONTROL: a schema with no verdicts at all still gets its size, as jq's += makes the path
        let none = j(&schema("{}", j("2"), &j("[]"), j("[]")).unwrap());
        assert_eq!(
            none.at("properties").at("verdicts").to_json(),
            r#"{"minItems":2,"maxItems":2}"#
        );
        // a step that is no object is refused
        assert!(schema(r#"{"properties":3}"#, j("1"), &j("[]"), j("[]")).is_err());
        assert!(schema("not json", j("1"), &j("[]"), j("[]")).is_err());
    }

    #[test]
    fn capability_names_are_empty_first_then_each_distinct_name_in_byte_order() {
        let classes = [
            "taste".to_string(),
            "pay".to_string(),
            "external".to_string(),
        ];
        assert_eq!(
            capability_names("physical\nexternal\n\nknowledge\n", &classes),
            r#"["","external","knowledge","pay","physical","taste"]"#
        );
        assert_eq!(capability_names("", &[]), r#"[""]"#);
    }

    #[test]
    fn missing_is_each_row_no_verdict_names() {
        let rows = "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"1\",\"line\":1}\n{\"project\":\"p\",\"owner\":\"o\",\"key\":\"2\"}\n";
        let got = "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"1\",\"verdict\":\"skip\"}\n";
        assert_eq!(
            missing(rows, got),
            vec![r#"{"project":"p","owner":"o","key":"2"}"#]
        );
        assert!(missing(
            rows,
            &format!(
                "{got}{}",
                "{\"project\":\"p\",\"owner\":\"o\",\"key\":\"2\"}"
            )
        )
        .is_empty());
        // NEGATIVE CONTROL: with no verdicts every row is missing
        assert_eq!(missing(rows, "\n").len(), 2);
    }
}
