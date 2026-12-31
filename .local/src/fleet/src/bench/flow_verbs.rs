//! fleet-bench's native waits and flow verbs: each reads what it reports from, then hands it to the
//! pure op (waits.rs, flow.rs). The settings are the bash entry's, the same env names and defaults,
//! so a caller or a bats seam that set one still does.

use super::native::{conf, time_arg};
use super::{board, flow, progress, waits};
use fleet_base::clock;
use fleet_base::json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

const TOOL: &str = "fleet-bench";

fn say(msg: &str) {
    fleet_base::call::say(TOOL, msg);
}

/// BENCH_NOW, else the clock (core.sh now).
fn now() -> i64 {
    std::env::var("BENCH_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(clock::now)
}

/// A BENCH_*_CMD's words with `args` after them: its stdout when it exits 0, stderr passing through.
fn read(cmd: &str, args: &[&str]) -> Option<String> {
    let mut words = cmd.split_whitespace();
    let out = fleet_base::output(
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
    let mut repo = fleet_base::var_or("BENCH_WAITS_REPO", "BlackNBrownStudios/.dotfiles");
    let mut job = fleet_base::var_or("BENCH_WAITS_JOB", "fast tier");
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
                    "--from" => from = Some(time_arg(v).ok_or(2)?),
                    _ => to = Some(time_arg(v).ok_or(2)?),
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
    let jobs_cmd = fleet_base::var_or("BENCH_JOBS_CMD", "schedules-sync jobs");
    let runs_cmd = fleet_base::var_or("BENCH_CI_RUNS_CMD", "schedules-sync runs");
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
                let t = time_arg(it.next().map_or("", String::as_str)).ok_or(2)?;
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
    let window_h: i64 = conf::whole("BENCH_WINDOW_H").map_err(|e| {
        say(&e);
        1
    })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_digits_or_what_the_clock_reads() {
        assert_eq!(time_arg("1700000000"), Some(1_700_000_000));
        assert_eq!(time_arg("@5"), Some(5));
        assert_eq!(time_arg("2026-12-09T05:00:00Z"), Some(1_796_792_400));
        assert_eq!(time_arg("no such day"), None);
    }

    #[test]
    fn a_window_must_end_after_it_starts() {
        assert_eq!(window(Some(10), Some(20), 5), Ok((10, 20)));
        assert_eq!(window(None, Some(20), 5), Ok((15, 20)));
        assert_eq!(window(Some(20), Some(20), 5), Err(2));
    }
}
