//! The newest observation of each session: the greatest `[observed, updated]`, the later line on a
//! tie, in session order (`so_newest` of session-outcomes.sh, which `run` still ranks by). The store
//! holds a row per session per observation, 157 MB on 2026-12-21, so the lines a read needs are
//! picked from their raw text and only those are parsed, and one row a session is kept. The pick may
//! keep too much, never too little: a line counts for every session id it names, nested ones too, and
//! a caller filters the rows it gets back.

use crate::json::{self, Value};
use crate::jsonl;
use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::path::Path;

const SESSION: &str = r#""session_id":"#;
const UPDATED: &str = r#""updated_epoch":"#;

/// What follows each `key` (written `"name":`) in a raw JSON line. A quote inside a JSON string is
/// escaped, so a transcript or title that quotes one never matches.
fn after<'a>(line: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    line.match_indices(key)
        .map(move |(i, _)| line[i + key.len()..].trim_start_matches(' '))
}

/// The string value of each `key` in a raw JSON line.
pub fn strings<'a>(line: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    after(line, key).filter_map(|v| Some(v.strip_prefix('"')?.split_once('"')?.0))
}

/// The latest `updated_epoch` a line names, whole seconds.
fn updated(line: &str) -> Option<i64> {
    after(line, UPDATED)
        .filter_map(|v| {
            let end = v.bytes().take_while(u8::is_ascii_digit).count();
            v[..end].parse().ok()
        })
        .max()
}

/// The newest row of each session updated since `since`, and of each in `also`. A row that names no
/// time counts as new. Other sessions may come back with it, on a row older than `since`.
pub fn since(
    store: &Path,
    since: i64,
    mut also: HashSet<String>,
) -> Result<BTreeMap<String, Value>, String> {
    let files = jsonl::files(store)?;
    for f in &files {
        jsonl::lines(f, |line| {
            if updated(line).is_none_or(|t| t >= since) {
                for id in strings(line, SESSION) {
                    if !also.contains(id) {
                        also.insert(id.to_string());
                    }
                }
            }
            ControlFlow::Continue(())
        })?;
    }
    fold(&files, |id| also.contains(id))
}

/// The newest row of each session whose id starts with `prefix`.
pub fn starting(store: &Path, prefix: &str) -> Result<BTreeMap<String, Value>, String> {
    let mut rows = fold(&jsonl::files(store)?, |id| id.starts_with(prefix))?;
    rows.retain(|id, _| id.starts_with(prefix));
    Ok(rows)
}

fn fold(
    files: &[std::path::PathBuf],
    want: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Value>, String> {
    let mut newest: BTreeMap<String, Value> = BTreeMap::new();
    for f in files {
        let (mut n, mut bad) = (0, false);
        jsonl::lines(f, |line| {
            n += 1;
            if !strings(line, SESSION).any(&want) {
                return ControlFlow::Continue(());
            }
            let Some(row) = json::parse(line) else {
                bad = true;
                return ControlFlow::Break(());
            };
            let Some(id) = row.at("session_id").as_str() else {
                return ControlFlow::Continue(());
            };
            match newest.get_mut(id) {
                Some(kept) if newer(kept, &row) => {}
                Some(kept) => *kept = row,
                None => {
                    newest.insert(id.to_string(), row);
                }
            }
            ControlFlow::Continue(())
        })?;
        if bad {
            return Err(format!("{}: line {n}: not JSON", f.display()));
        }
    }
    Ok(newest)
}

/// Whether `a` was observed after `b`, then updated after it.
fn newer(a: &Value, b: &Value) -> bool {
    let by = |key: &str| json::cmp(a.at(key), b.at(key));
    by("observed").then_with(|| by("updated")).is_gt()
}
