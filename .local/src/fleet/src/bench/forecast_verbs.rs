//! fleet-bench's native forecast verbs (forecast.sh's cmd_waits, cmd_flow and cmd_vs): each reads what
//! it reports from, then hands it to the same pure op the `store` ops call (waits.rs, flow.rs). The
//! settings are the bash entry's, the same env names and defaults, so a caller or a bats seam that set
//! one still does. `new_forecast_scores` is sample.sh's scoring of the frozen forecasts that resolved.

use super::{board, flow, progress, waits};
use crate::clock;
use crate::json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const TOOL: &str = "fleet-bench";

fn say(msg: &str) {
    crate::call::say(TOOL, msg);
}

/// A setting: the env var when set and not empty, else its default (`: "${X:=default}"`).
fn setting(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// BENCH_NOW, else the clock (core.sh now).
fn now() -> i64 {
    std::env::var("BENCH_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(clock::now)
}

/// An epoch from an epoch or anything `date -d` reads (core.sh throughput_epoch); the error is the
/// exit code, 2, with date's own message already on stderr.
fn epoch_of(text: &str) -> Result<i64, i32> {
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse().map_err(|_| 2);
    }
    let out = crate::output(
        Command::new("date")
            .args(["-d", text, "+%s"])
            .stderr(Stdio::inherit()),
    )
    .map_err(|_| 2)?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .ok()
        .filter(|_| out.status.success())
        .ok_or(2)
}

/// A BENCH_*_CMD's words with `args` after them: its stdout when it exits 0, stderr passing through.
fn read(cmd: &str, args: &[&str]) -> Option<String> {
    let mut words = cmd.split_whitespace();
    let out = crate::output(
        Command::new(words.next()?)
            .args(words)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The first JSON value in `text` (a file read as `--jobs <(printf ...)` was), `[]` for none.
fn first(text: &str, name: &str) -> Result<Value, String> {
    Ok(board::values_in(text, name)?
        .into_iter()
        .next()
        .unwrap_or(Value::Arr(Vec::new())))
}

fn out(text: &str) -> i32 {
    let mut o = std::io::stdout().lock();
    i32::from(
        o.write_all(text.as_bytes())
            .and_then(|()| o.flush())
            .is_err(),
    )
}

/// `--from`/`--to` as epochs, `to` defaulting to now and `from` to `to` less `span` seconds; a window
/// that ends before it starts is the caller's 2.
pub(crate) fn window(from: Option<i64>, to: Option<i64>, span: i64) -> Result<(i64, i64), i32> {
    let to = to.unwrap_or_else(now);
    let from = from.unwrap_or(to - span);
    if to > from {
        Ok((from, to))
    } else {
        say("--to must be after --from");
        Err(2)
    }
}

/// `fleet-bench waits [--repo R] [--job PREFIX] [--from T] [--to T] [--json]`.
pub fn waits_verb(args: &[String]) -> i32 {
    run(waits_run(args))
}

fn run(r: Result<i32, i32>) -> i32 {
    r.unwrap_or_else(|c| c)
}

fn waits_run(args: &[String]) -> Result<i32, i32> {
    let usage = "usage: fleet-bench waits [--repo R] [--job PREFIX] [--from T] [--to T] [--json]";
    let mut repo = setting("BENCH_WAITS_REPO", "BlackNBrownStudios/.dotfiles");
    let mut job = setting("BENCH_WAITS_JOB", "fast tier");
    let (mut from, mut to, mut json) = (None, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--repo" | "--job" | "--from" | "--to" => {
                let v = it.next().filter(|v| !v.is_empty()).ok_or_else(|| {
                    say(usage);
                    2
                })?;
                match a.as_str() {
                    "--repo" => repo = v.clone(),
                    "--job" => job = v.clone(),
                    "--from" => from = Some(epoch_of(v)?),
                    _ => to = Some(epoch_of(v)?),
                }
            }
            _ => {
                say(usage);
                return Err(2);
            }
        }
    }
    let (from, to) = window(from, to, 7200)?;
    let since = clock::utc_z(from);
    let jobs_cmd = setting("BENCH_JOBS_CMD", "schedules-sync jobs");
    let runs_cmd = setting("BENCH_CI_RUNS_CMD", "schedules-sync runs");
    let Some(jobs) = read(&jobs_cmd, &[&repo, "--since", &since]) else {
        say(&format!("waits: the job archive is unreadable for {repo}"));
        return Ok(1);
    };
    let runs = read(&runs_cmd, &[&repo, "--since", &since]).unwrap_or_else(|| {
        say(&format!(
            "waits: the run ledger is unreadable for {repo}, so every branch reads -"
        ));
        "[]".into()
    });
    let fail = |e: String| {
        say(&format!("store: {e}"));
        1
    };
    let (jobs, runs) = (
        first(&jobs, "--jobs").map_err(fail)?,
        first(&runs, "--runs").map_err(fail)?,
    );
    let d = waits::waits(&jobs, &runs, to, &job, &repo);
    Ok(out(&if json {
        d.to_json() + "\n"
    } else {
        waits::waits_text(&d)
    }))
}

/// `fleet-bench flow [--from T] [--to T] [--json] [--hourly]`.
pub fn flow_verb(args: &[String]) -> i32 {
    run(flow_run(args))
}

fn flow_run(args: &[String]) -> Result<i32, i32> {
    let usage = "usage: fleet-bench flow [--from T] [--to T] [--json] [--hourly]";
    let (mut from, mut to, mut json, mut hourly) = (None, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--hourly" => hourly = true,
            "--from" | "--to" => {
                let t = epoch_of(it.next().map_or("", String::as_str))?;
                if a == "--from" {
                    from = Some(t)
                } else {
                    to = Some(t)
                }
            }
            _ => {
                say(usage);
                return Err(2);
            }
        }
    }
    let window_h: i64 = setting("BENCH_WINDOW_H", "24").parse().unwrap_or(24);
    let (from, to) = window(from, to, window_h * 3600)?;
    let log = progress::Log::at(&progress::dir());
    if !log.has() {
        return Ok(out(if json {
            "null\n"
        } else {
            "flow: no samples yet\n"
        }));
    }
    let rows = log.all().map_err(|e| {
        say(&format!("store: {e}"));
        1
    })?;
    let mut f = flow::flow(&flow::Log::new(&rows), from as f64, to as f64);
    if !hourly {
        f.retain(|(k, _)| k != "hourly");
    }
    let v = Value::Obj(f);
    Ok(out(&if json {
        v.to_json() + "\n"
    } else {
        flow::flow_text(&v)
    }))
}

/// `fleet-bench vs [<label>|latest] [--json]`: a frozen forecast against what the fleet did since.
pub fn vs_verb(args: &[String]) -> i32 {
    run(vs_run(args))
}

fn vs_run(args: &[String]) -> Result<i32, i32> {
    let mut json = false;
    let mut label = "latest".to_string();
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            s if s.starts_with('-') => {
                say("usage: fleet-bench vs [<label>|latest] [--json]");
                return Err(2);
            }
            s => label = s.to_string(),
        }
    }
    let dir = progress::dir();
    let no_baseline = || {
        say(&format!(
            "no baseline {label}: freeze one with fleet-bench forecast --baseline <label>"
        ));
        1
    };
    let frozen = rows_of(&dir.join("forecasts.jsonl")).map_err(|_| no_baseline())?;
    let want = Value::Str(label.clone());
    let b = frozen
        .into_iter()
        .rev()
        .find(|r| label == "latest" || r.at("label") == &want)
        .ok_or_else(no_baseline)?;
    let made = b.at("made_epoch").as_f64().map_or(0, |m| m as i64);
    let fail = |e: String| {
        say(&format!("store: {e}"));
        1
    };
    let rows = progress::Log::at(&dir).since(made).map_err(fail)?;
    let v = flow::vs(&flow::Log::new(&rows), &b, now() as f64).map_err(fail)?;
    Ok(out(&if json {
        v.to_json() + "\n"
    } else {
        flow::vs_text(&v)
    }))
}

/// Every JSON value in a file; none for one that is missing.
fn rows_of(f: &Path) -> Result<Vec<Value>, String> {
    match std::fs::read(f) {
        Ok(b) => board::values_in(&String::from_utf8_lossy(&b), &f.display().to_string()),
        Err(_) => Ok(Vec::new()),
    }
}

/// sample.sh's new_forecast_scores: a score line for each frozen forecast that resolved and has none
/// yet. One frozen with no scheduled session has no end to measure, so it is never scored.
pub fn new_forecast_scores(dir: &Path, now: i64, horizon: f64) -> Result<String, String> {
    // a log that does not parse scores nothing (the jq this replaced failed closed on both), never every forecast again
    let Ok(frozen) = rows_of(&dir.join("forecasts.jsonl")) else {
        return Ok(String::new());
    };
    let key = |r: &Value| format!("{} {}", r.at("label").text(), r.at("made_epoch").text());
    let Ok(scored) = rows_of(&dir.join("forecast-scores.jsonl")) else {
        return Ok(String::new());
    };
    let done: Vec<String> = scored.iter().map(key).collect();
    let todo: Vec<&Value> = frozen
        .iter()
        .filter(|r| !r.at("schedule").items().is_empty() && !done.contains(&key(r)))
        .collect();
    let Some(min) = todo
        .iter()
        .filter_map(|r| r.at("made_epoch").as_f64())
        .reduce(f64::min)
    else {
        return Ok(String::new());
    };
    let rows = progress::Log::at(dir).since(min as i64)?;
    let log = flow::Log::new(&rows);
    let mut out = String::new();
    for b in todo {
        if let Some(s) = flow::forecast_score(&log, b, now as f64, horizon)? {
            out += &(s.to_json() + "\n");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn bench(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("verbs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_epoch_is_digits_or_what_date_reads() {
        assert_eq!(epoch_of("1700000000"), Ok(1_700_000_000));
        assert_eq!(epoch_of("@5"), Ok(5));
        assert_eq!(epoch_of("2026-12-09T05:00:00Z"), Ok(1_796_792_400));
        assert_eq!(epoch_of("no such day"), Err(2));
    }

    #[test]
    fn a_window_must_end_after_it_starts() {
        assert_eq!(window(Some(10), Some(20), 5), Ok((10, 20)));
        assert_eq!(window(None, Some(20), 5), Ok((15, 20)));
        assert_eq!(window(Some(20), Some(20), 5), Err(2));
    }

    #[test]
    fn new_forecast_scores_is_empty_with_nothing_frozen_or_nothing_scheduled() {
        let d = bench("scores");
        assert_eq!(new_forecast_scores(&d, 100, 48.0), Ok(String::new()));
        fs::write(
            d.join("forecasts.jsonl"),
            "{\"label\":\"a\",\"made_epoch\":1,\"schedule\":[]}\n",
        )
        .unwrap();
        assert_eq!(new_forecast_scores(&d, 100, 48.0), Ok(String::new()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_scores_log_that_does_not_parse_scores_nothing() {
        let d = bench("corrupt");
        fs::write(
            d.join("forecasts.jsonl"),
            "{\"label\":\"a\",\"made_epoch\":1,\"schedule\":[{\"session_id\":\"s\"}]}\n",
        )
        .unwrap();
        fs::write(d.join("forecast-scores.jsonl"), "{\"label\":\n").unwrap();
        assert_eq!(new_forecast_scores(&d, 100, 48.0), Ok(String::new()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_forecast_already_scored_is_not_scored_again() {
        let d = bench("done");
        fs::write(
            d.join("forecasts.jsonl"),
            "{\"label\":\"a\",\"made_epoch\":1,\"schedule\":[{\"session_id\":\"s\"}]}\n",
        )
        .unwrap();
        fs::write(
            d.join("forecast-scores.jsonl"),
            "{\"label\":\"a\",\"made_epoch\":1}\n",
        )
        .unwrap();
        assert_eq!(new_forecast_scores(&d, 100, 48.0), Ok(String::new()));
        let _ = fs::remove_dir_all(&d);
    }
}
