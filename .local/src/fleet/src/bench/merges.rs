//! merge-rows' choice of checkouts (plan P148): which project and path each project the samples since
//! a time name is read from, and when each merge landed. native/throughput_run.rs does the reads: the
//! project map, its index, the samples, and the git fetch and log and the PR store of each checkout.

use super::reds::key;
use super::vals::{each, entry_key};
use crate::clock::iso_epoch;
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
    for n in json::unique(names) {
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

/// When each merge into `branch` landed, in `[since, until]`: a PR's `merged_at` (`prs`, the PR store's
/// rows), and the commit date only of a commit no PR merged (`commits`, `<sha> <epoch>` a line). A PR's
/// own commit can be hours older than its merge: a merge queue pushes the one it built and tested, so by
/// commit date a landing after a long wait read as 0/h (#6702: built 11:14Z, merged 22:14Z).
pub fn landed(prs: &Value, branch: &str, commits: &str, since: i64, until: i64) -> Vec<i64> {
    let prs = prs.items();
    let by_pr: BTreeSet<&str> = prs
        .iter()
        .filter_map(|p| p.at("merge_sha").as_str())
        .collect();
    let merged = prs
        .iter()
        .filter(|p| p.at("base").as_str() == Some(branch))
        .filter_map(|p| iso_epoch(p.at("merged_at").as_str()?));
    let pushed = commits
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(sha, _)| !by_pr.contains(sha))
        .filter_map(|(_, at)| at.parse().ok());
    merged
        .chain(pushed)
        .filter(|at| (since..=until).contains(at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pr_lands_at_its_merged_at_and_a_push_at_its_commit_date() {
        let at = |s: &str| iso_epoch(s).unwrap();
        let (built, merged) = (at("2026-12-22T11:14:48Z"), at("2026-12-22T22:14:10Z"));
        let (since, until) = (at("2026-12-22T21:00:00Z"), at("2026-12-22T23:00:00Z"));
        let prs = json::parse(
            r#"[{"base":"main","merged_at":"2026-12-22T22:14:10Z","merge_sha":"aa"},
                {"base":"side","merged_at":"2026-12-22T22:20:00Z","merge_sha":"bb"},
                {"base":"main","merged_at":"2026-12-22T23:30:00Z","merge_sha":"cc"}]"#,
        )
        .unwrap();
        // The queue's old commit is outside the window; cc's is inside, but its PR merged after it.
        let pushed = until - 60;
        let commits = format!("cc {}\ndd {pushed}\naa {built}\n", until - 30);
        assert_eq!(
            landed(&prs, "main", &commits, since, until),
            [merged, pushed]
        );
        // NEGATIVE CONTROL: at its commit's own hour the PR had not merged
        let early = landed(&prs, "main", &commits, built - 60, built + 3600);
        assert!(early.is_empty(), "{early:?}");
        // a repo the store does not list counts its commits
        let commits = format!("aa {built}");
        assert_eq!(
            landed(&Value::Null, "main", &commits, built - 60, until),
            [built]
        );
    }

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
