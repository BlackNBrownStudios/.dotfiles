//! The scorecard's reader verbs: `headline`, the last window in one line (the popup, the morning
//! briefing), `sessions --json`, one row per window session (day-log's Sessions table), and `stats
//! --json`, each session's whole life (session-outcomes). Each reads the progress log, the scores and
//! pr-ci stores and, for sessions, the outcomes store and the fleet-cost file, and has scorecard.rs
//! or stats.rs shape them. The daily scorecard itself stays the bash entry's until P254b.

use super::{conf, io};
use crate::bench::scorecard::{self, stats};
use crate::bench::{board, items, progress, sample};
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::path::Path;

/// The rows of the jsonl file `f` whose `field` is at or past `since` in jq's order (a number
/// compares by value, a string, array or object counts as later, null and a bool as earlier). A
/// missing or empty file has none, and a row that is not JSON ends the read, as jq did.
fn in_window(f: &Path, field: &str, since: i64) -> Vec<Value> {
    let text = std::fs::read_to_string(f).unwrap_or_default();
    let since = Value::Num(since as f64);
    json::values(&text)
        .into_iter()
        .filter(|r| json::cmp(r.at(field), &since) != Ordering::Less)
        .collect()
}

/// The bench dir's file `name`.
fn bench_file(name: &str) -> Result<std::path::PathBuf, String> {
    Ok(conf::bench_dir()?.join(name))
}

/// pr-ci's rows merged since `since` that a session claimed.
fn ci_window(since: i64) -> Result<Vec<Value>, String> {
    Ok(
        in_window(&bench_file("pr-ci.jsonl")?, "merged_epoch", since)
            .into_iter()
            .filter(scorecard::claimed)
            .collect(),
    )
}

/// The start of the window ending at `t`: BENCH_WINDOW_H before it.
fn window_start(t: i64) -> Result<i64, String> {
    Ok(t - conf::whole("BENCH_WINDOW_H")? * 3600)
}

/// One row per session sampled since `since` (sample.rs `window`), a sample owning at most
/// BENCH_GAP_CAP_MIN.
fn window_stats(log: &progress::Log, since: i64) -> Result<Vec<Value>, String> {
    let cap = conf::whole("BENCH_GAP_CAP_MIN")? * 60;
    let p = board::values_in(&log.cat(since), "progress")?;
    sample::window(since as f64, cap as f64, &p)
}

/// {session id: dollars in the window} from the fleet cost's session rows (billed where a session
/// reports cost, priced from tokens otherwise), read from BENCH_FLEET_COST_FILE, the 24h file the
/// hub's Costs card reads. Null when it cannot answer: a BENCH_PROM_TSV replay, or a file unreadable
/// or older than four of the sampler's tries (BENCH_FLEET_COST_EVERY_MIN).
pub fn spend_by_session(now: i64) -> Value {
    if std::env::var("BENCH_PROM_TSV").is_ok_and(|v| !v.is_empty()) {
        return Value::Null;
    }
    let Ok(every) = conf::whole("BENCH_FLEET_COST_EVERY_MIN") else {
        return Value::Null;
    };
    let text = std::fs::read_to_string(conf::get("BENCH_FLEET_COST_FILE")).unwrap_or_default();
    json::parse(text.trim()).map_or(Value::Null, |c| spend_of(&c, now - every * 240))
}

/// The cost document's `by_session` as {sid: usd}, the last row of a sid winning; null when the
/// document is older than `oldest` (`as_of_epoch`, 0 when it has none).
fn spend_of(cost: &Value, oldest: i64) -> Value {
    let as_of = cost.at("as_of_epoch");
    let as_of = if as_of.truthy() {
        as_of
    } else {
        &Value::Num(0.0)
    };
    if json::cmp(as_of, &Value::Num(oldest as f64)) == Ordering::Less {
        return Value::Null;
    }
    let mut kv = Vec::new();
    for r in cost.at("by_session").items() {
        json::put_key(&mut kv, &r.at("sid").text(), r.at("usd").clone());
    }
    Value::Obj(kv)
}

/// {session id: its newest outcome cut to what the session rows join}; null when the store cannot
/// be read, which is said.
fn outcomes_cut() -> Value {
    let cut = |o: &Value| {
        let mut v = o.fields(&["prs_merged", "reverted_7d", "cost_usd", "edits", "activity"]);
        v.put(
            "tool_errors",
            o.dig(&["hard_errors", "tool_errors"]).clone(),
        );
        v
    };
    let all = conf::outcomes_dir().and_then(|d| items::Outcomes::load(&d));
    match all {
        Ok(all) => Value::Obj(
            all.rows()
                .filter_map(|(sid, row)| json::parse(row).map(|o| (sid.clone(), cut(&o))))
                .collect(),
        ),
        Err(e) => {
            io::say(&e);
            Value::Null
        }
    }
}

/// The progress log under the bench dir.
fn log() -> progress::Log {
    progress::Log::at(&progress::dir())
}

/// Prints `r`'s text, or says its error and fails.
fn print(r: Result<String, String>) -> i32 {
    match r {
        Ok(text) => {
            io::out(&text);
            0
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

/// `fleet-bench headline`: the window's sessions, ticks, waits and stalls, its scored ETAs and the
/// CI reds of its merges, in one line.
pub(super) fn headline_verb(_args: &[String]) -> i32 {
    let log = log();
    if !log.has() {
        io::out("bench: no samples yet\n");
        return 0;
    }
    print(headline(&log, io::now()))
}

fn headline(log: &progress::Log, t: i64) -> Result<String, String> {
    let since = window_start(t)?;
    let scores = in_window(&bench_file("scores.jsonl")?, "done_epoch", since);
    scorecard::headline(
        &conf::get("BENCH_WINDOW_H"),
        &window_stats(log, since)?,
        &scores,
        &ci_window(since)?,
    )
}

/// `fleet-bench sessions --json`: one JSON object per window session, most working time first.
pub(super) fn sessions_verb(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("--json") {
        io::say("usage: fleet-bench sessions --json");
        return 2;
    }
    let log = log();
    if !log.has() {
        return 0;
    }
    print(session_rows(&log, io::now()))
}

/// The session rows of the window ending at `t`: the scorecard's depth table reads them too.
fn session_rows(log: &progress::Log, t: i64) -> Result<String, String> {
    let since = window_start(t)?;
    Ok(scorecard::session_rows(
        &window_stats(log, since)?,
        &outcomes_cut(),
        &spend_by_session(t),
        &ci_window(since)?,
    ))
}

/// `stats`' arguments: `--json` and an optional `--since <epoch>` (default 0), in any order; the
/// first other word ends them. None when `--json` is missing or the epoch is not a whole number.
fn stats_since(args: &[String]) -> Option<i64> {
    let (mut json, mut since) = (false, Some("0"));
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--since" => since = it.next().map(String::as_str),
            _ => {
                json = false;
                break;
            }
        }
    }
    let since = since.filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))?;
    json.then(|| since.parse().ok()).flatten()
}

/// `fleet-bench stats --json [--since E]`: one JSON object per session sampled or merging a PR since
/// E (default: all of it), its whole life from the progress samples and pr-ci.
pub(super) fn stats_verb(args: &[String]) -> i32 {
    let Some(since) = stats_since(args) else {
        io::say("usage: fleet-bench stats --json [--since <epoch>]");
        return 2;
    };
    let rows = window_stats(&log(), since)
        .and_then(|w| Ok((w, ci_window(since)?)))
        .and_then(|(w, ci)| stats::bench_stats(&w, ci));
    print(rows.map(|vs| io::json_lines(&vs)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn in_window_keeps_rows_at_or_past_since_in_jq_order() {
        let d = std::env::temp_dir().join(format!("scorecard-run-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("rows.jsonl");
        assert!(
            in_window(&f, "e", 0).is_empty(),
            "a missing file has no rows"
        );
        std::fs::write(
            &f,
            "{\"e\":9}\n{\"e\":10}\n{\"e\":11}\n{\"e\":\"x\"}\n{\"e\":null}\n{\"e\":true}\n{}\n{\"e\":[]}\nnot json\n{\"e\":99}\n",
        )
        .unwrap();
        let kept: Vec<String> = in_window(&f, "e", 10)
            .iter()
            .map(|r| r.at("e").to_json())
            .collect();
        assert_eq!(kept, ["10", "11", "\"x\"", "[]"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn spend_of_maps_sids_and_refuses_a_stale_file() {
        let c = parse(r#"{"as_of_epoch":100,"by_session":[{"sid":"a","usd":1},{"sid":"b"},{"sid":"a","usd":3}]}"#).unwrap();
        assert_eq!(spend_of(&c, 100).to_json(), r#"{"a":3,"b":null}"#);
        assert!(spend_of(&c, 101).is_null(), "older than oldest");
        let none = parse(r#"{"by_session":[{"sid":"a","usd":1}]}"#).unwrap();
        assert!(spend_of(&none, 1).is_null(), "no as_of_epoch reads as 0");
        assert_eq!(spend_of(&none, 0).to_json(), r#"{"a":1}"#);
        assert_eq!(
            spend_of(&parse(r#"{"as_of_epoch":5}"#).unwrap(), 0).to_json(),
            "{}"
        );
    }

    #[test]
    fn stats_takes_json_and_a_whole_since_in_any_order() {
        assert_eq!(stats_since(&args(&["--json"])), Some(0));
        assert_eq!(stats_since(&args(&["--since", "12", "--json"])), Some(12));
        assert_eq!(stats_since(&args(&["--json", "--since", "12"])), Some(12));
        assert_eq!(stats_since(&[]), None, "--json is needed");
        assert_eq!(
            stats_since(&args(&["--json", "--since"])),
            None,
            "--since takes a value"
        );
        assert_eq!(stats_since(&args(&["--json", "--since", "-1"])), None);
        assert_eq!(stats_since(&args(&["--json", "--since", "1x"])), None);
        assert_eq!(
            stats_since(&args(&["--json", "x"])),
            None,
            "another word ends --json"
        );
    }
}
