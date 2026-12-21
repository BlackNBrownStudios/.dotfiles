//! merge-rows' choice of checkouts (plan P148): which project and path each project the samples since
//! a time name is read from. native/throughput_run.rs does the reads: the project map, its index, the
//! samples, and the git fetch and log over each line printed here.

use super::reds::key;
use super::review::unique_vals;
use super::vals::{each, entry_key};
use crate::json::{self, Value};
use std::collections::BTreeSet;

/// `$obj[$k]` for a string key; a non-string key fails, as jq's index does.
fn at<'a>(obj: &'a Value, k: &Value) -> Result<&'a Value, String> {
    match k {
        Value::Str(s) => key(obj, s),
        k => Err(format!("cannot index object with {}", k.to_json())),
    }
}

/// `v // ""` as interpolated text, and whether it was empty.
fn or_empty(v: &Value) -> Value {
    match v {
        v if v.truthy() => v.clone(),
        _ => Value::Str(String::new()),
    }
}

/// jq's `ascii_downcase`, which only a string has.
fn downcase(v: &Value) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(s.to_ascii_lowercase()),
        v => Err(format!("{} cannot be ascii_downcased", v.to_json())),
    }
}

/// The paths of the map turned round: each path's project name, the last one written winning.
fn by_name(map: &Value) -> Result<Value, String> {
    let mut out = Value::Obj(Vec::new());
    if let Value::Obj(kv) = key(map, "paths")? {
        for (k, v) in kv {
            out.put(&entry_key(v), Value::Str(k.clone()));
        }
    } else {
        each(key(map, "paths")?)?;
    }
    Ok(out)
}

/// merge-rows' checkouts: `(project, path)` for each project named by a sample at or after `since`,
/// its path from the map by its index name, else from the longest indexed base it starts with
/// (`<base>-`), else the project with an empty path; sorted, each once.
pub fn merge_paths(
    since: i64,
    map: &Value,
    index: &Value,
    rows: &[Value],
) -> Result<Vec<(String, String)>, String> {
    let path = by_name(map)?;
    let mut bases = Vec::new();
    if let Value::Obj(kv) = index {
        for (b, v) in kv {
            let p = or_empty(at(&path, v)?);
            if !b.is_empty() && p != Value::Str(String::new()) {
                bases.push((b.as_str(), p));
            }
        }
    }
    let since = Value::Num(since as f64);
    let mut names = Vec::new();
    for r in rows {
        if json::cmp(key(r, "epoch")?, &since) != std::cmp::Ordering::Less {
            let p = key(r, "project")?;
            if *p != Value::Str(String::new()) {
                names.push(p.clone());
            }
        }
    }
    let mut checkouts = BTreeSet::new();
    for n in unique_vals(names) {
        let low = downcase(&n)?;
        let alias = key(index, &low)?;
        let k = if alias.truthy() { alias } else { &n };
        let direct = or_empty(at(&path, k)?);
        checkouts.insert(if direct != Value::Str(String::new()) {
            (n.text(), direct.text())
        } else {
            let hit = bases
                .iter()
                .filter(|(b, _)| low.starts_with(&format!("{b}-")))
                .fold(None, |m: Option<&(&str, Value)>, x| match m {
                    Some(m) if x.0.chars().count() < m.0.chars().count() => Some(m),
                    _ => Some(x),
                });
            match hit {
                Some((b, p)) => (b.to_string(), p.text()),
                None => (n.text(), String::new()),
            }
        });
    }
    Ok(checkouts.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_paths_reads_direct_then_longest_base_then_none() {
        let map = json::parse(
            r#"{"paths":{"/src/dot":"dotfiles","/src/home":"home-config","/src/game":"game"}}"#,
        )
        .unwrap();
        let index = json::parse(
            r#"{"dotfiles":"dotfiles","dot":"dotfiles","home":"home-config","game":"game"}"#,
        )
        .unwrap();
        let rows = json::values(
            r#"{"epoch":5,"project":"Dot"}
{"epoch":9,"project":"home-x-y"}
{"epoch":9,"project":"game"}
{"epoch":9,"project":"lone"}
{"epoch":9,"project":""}
{"epoch":1,"project":"old"}
{"epoch":9,"project":"game"}"#,
        );
        let out = merge_paths(5, &map, &index, &rows).unwrap();
        let want = [
            ("Dot", "/src/dot"),
            ("game", "/src/game"),
            ("home", "/src/home"),
            ("lone", ""),
        ];
        assert_eq!(out, want.map(|(p, d)| (p.to_string(), d.to_string())));
    }

    #[test]
    fn merge_paths_fails_on_a_project_that_is_no_string() {
        let map = json::parse(r#"{"paths":{}}"#).unwrap();
        let rows = json::values(r#"{"epoch":9,"project":3}"#);
        assert!(merge_paths(0, &map, &Value::Obj(Vec::new()), &rows).is_err());
    }
}
