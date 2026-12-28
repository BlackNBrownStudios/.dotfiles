//! `fleet-bench bottleneck`: the hours lost in the window, and the checks the fleet-bottleneck,
//! fleet-waiting and pool-wait watches run. This gathers the reads; scorecard.rs shapes the rows and
//! the trip lines.
//!
//! - `store bottleneck-section --now T`: the scorecard's Bottlenecks section.
//!
//! A pool's job-hours are the full queue waits of the jobs of completed runs created in the last 24h
//! whatever the window, from the runner exporter's job records (github_job_queue_seconds_sum, the list
//! fleet-bench throughput's quantiles come from). A run created earlier or still going is not in it, so
//! it is not the wait inside a day, which is the sampled cc:pool_waiting gauge's job-hours: on 2026-12-12
//! the gauge read 6,979 personal job-hours (within 3% of GitHub's job records) and the archive 4,298,
//! short an overnight backlog created before its window (ar-9454, ar-9470).
//!
//! A job GitHub's own runners took keeps the kind it would have on ours, so its wait would read as that
//! pool's: on 2026-12-15, 561 of personal's 715 job-hours were GitHub's queue at the Team plan's 60
//! concurrent jobs. `hosted="true"` series are their own pool, github-hosted (ar-9841). It stays under
//! pool_wait_mean_minutes_max: GitHub's queue slows merges too, and a plan or routing change is the
//! human's capacity call.

use super::io;
use super::{conf, throughput_run};
use crate::bench::scorecard::{self, Bottleneck, STALLED, WAITING};
use crate::bench::{board, progress, sample, vals, watch};
use crate::call::{whole, Call};
use crate::json::{self, Value};
use agent_core::prom::{self, HOSTED, W};
use std::path::Path;
use std::process::{Command, Stdio};

const USAGE: &str = "usage: fleet-bench bottleneck [--json | --check [stalled|waiting|pools]]";

/// The runner exporter's job list, which the pool rows read, is completed runs created in the last 24h.
const POOL_WAIT_WINDOW_H: &str = "24";

/// A pool query's series, GitHub's runners' as their own pool.
fn by_pool(series: &str) -> String {
    format!(r#"label_replace({W} ({series}), "pool", "{HOSTED}", "hosted", "true")"#)
}

/// An instant query's series at `t`; none when Prometheus is unreadable or a recorded series replays
/// (BENCH_PROM_TSV), which holds no answer to these. No series is an empty answer, not an unreadable one:
/// the exporter lists only the last 24h's jobs, so a restart or a long idle leaves it empty (ar-9658).
fn series(query: &str, t: i64) -> Option<Vec<Value>> {
    if !conf::get("BENCH_PROM_TSV").is_empty() {
        return None;
    }
    let answer = json::parse(&prom::q(query, Some(&t.to_string())).ok()?)?;
    match answer.at("data").at("result") {
        Value::Arr(rows) => Some(rows.clone()),
        _ => None,
    }
}

/// A series' number.
fn number(row: &Value) -> Option<Value> {
    json::tonumber(&row.at("value").items().get(1)?.text())
}

/// `{pool: number}` over the query's series, null when it is unreadable.
fn pool_map(query: &str, t: i64) -> Value {
    let read = || {
        let mut out = Value::obj(vec![]);
        for r in series(query, t)? {
            let pool = r.at("metric").at("pool").as_str().unwrap_or("-");
            out.put(pool, number(&r)?);
        }
        Some(out)
    };
    read().unwrap_or(Value::Null)
}

/// `{pool: {what: "<repo> <workflow>", h}}`: each pool's workflow whose finished jobs waited the most
/// job-hours, null when unreadable.
fn pool_top(t: i64) -> Value {
    let query = format!(
        "topk by (pool) (1, {})",
        by_pool(r#"github_job_queue_seconds_sum{workflow!=""}"#)
    );
    let read = || {
        let mut out = Value::obj(vec![]);
        for r in series(&query, t)? {
            let m = r.at("metric");
            let (Some(pool), Some(repo)) = (m.at("pool").as_str(), m.at("repo").as_str()) else {
                continue;
            };
            let what = format!("{repo} {}", m.at("workflow").text());
            let h = Value::Num(number(&r)?.f() / 3600.0);
            out.put(pool, Value::obj(vec![("what", Value::Str(what)), ("h", h)]));
        }
        Some(out)
    };
    read().unwrap_or(Value::Null)
}

/// The rows and branches the report and the pool check read, as `scope` cuts them: `all`, or `pools`,
/// which reads the pool rows alone.
fn data(t: i64, scope: &str) -> Result<Value, String> {
    let sum = by_pool("github_job_queue_seconds_sum");
    let pool = pool_map(&format!("sum by (pool) ({sum}) / 3600"), t);
    let count = by_pool("github_job_queue_seconds_count");
    let jobs = pool_map(&format!("sum by (pool) ({count})"), t);
    let top = pool_top(t);
    let (stats, runs) = if scope == "all" {
        let since = t - conf::whole("BENCH_WINDOW_H")? * 3600;
        let runs = throughput_run::runs_between(since, t).unwrap_or_default();
        (window(&samples(t)?, t)?, runs)
    } else {
        (Vec::new(), String::new())
    };
    let b = Bottleneck {
        scope,
        pool: &pool,
        jobs: &jobs,
        top: &top,
        w: stats.iter().collect(),
        runs: scorecard::run_rows(&runs),
    };
    Ok(b.data())
}

/// The window's session samples.
fn samples(t: i64) -> Result<Vec<Value>, String> {
    let since = t - conf::whole("BENCH_WINDOW_H")? * 3600;
    board::values_in(&progress::Log::at(&progress::dir()).cat(since), "progress")
}

/// sample.sh `window_stats` over the samples: one row a session.
fn window(rows: &[Value], t: i64) -> Result<Vec<Value>, String> {
    let since = t - conf::whole("BENCH_WINDOW_H")? * 3600;
    let cap = conf::whole("BENCH_GAP_CAP_MIN")? * 60;
    sample::window(since as f64, cap as f64, rows)
}

/// The Bottlenecks section: the hours lost, biggest first, and the branches behind the failed runs.
fn section(t: i64) -> Result<String, String> {
    let win = conf::get("BENCH_WINDOW_H");
    let table = scorecard::bottleneck_table(&data(t, "all")?);
    Ok(format!(
        "## Bottlenecks\n\nHours lost over the last {win}h, from counts. The units differ, so the order says where to look first and the rows do not add up.\n\n{table}"
    ))
}

/// The bar `name` in KPI_THRESHOLDS.
fn bound(name: &str) -> Result<Value, String> {
    let bars = conf::get("KPI_THRESHOLDS");
    let lines = crate::front::settings()
        .and_then(|s| s.kpi_lines(Path::new(&bars)))
        .unwrap_or_default();
    vals::kv_last(&lines, name)
        .and_then(json::parse)
        .ok_or_else(|| format!("no {name} in {bars}"))
}

/// The runners hold in force that stopped the session sampler (the shepherd, a oneshot runner), as
/// agent-hold check's `held: <resource> since <time> by ...` line; None when neither `runners` nor
/// `runners.<host>` holds, a check could not run, or the hold began after the sampler had already gone
/// stale (its `since` past the newest sample plus the gap cap): a sampler dead for another cause stays
/// red. The two agentctl@.service and .local/lib/runners-hold.sh read, and as there only check's exit 1
/// is a hold, so a broken agent-hold never reads held.
fn runners_held(newest: f64, cap_s: f64) -> Option<String> {
    let cmd = io::words(&conf::get("BENCH_HOLD_CHECK_CMD"));
    let (prog, args) = cmd.split_first()?;
    let holds = [
        "runners".to_string(),
        format!("runners.{}", crate::hosts::short_name()),
    ];
    let held = holds.iter().find_map(|r| {
        let out = crate::output(
            Command::new(prog)
                .args(args)
                .args([r.as_str(), "--no-caller"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()?;
        if out.status.code() != Some(1) {
            return None;
        }
        let mark = format!("held: {r} since ");
        let line = String::from_utf8_lossy(&out.stdout)
            .lines()
            .find(|l| l.starts_with(&mark))?
            .to_string();
        let since = io::epoch(line[mark.len()..].split_whitespace().next()?)?;
        (since as f64 <= newest + cap_s).then_some(line)
    });
    held
}

/// `--check stalled` and `--check waiting`: the line naming each session whose unbroken run up to the
/// newest sample is past `<check>_session_hours_max`, or nothing. Stalled is a session STALLED, not held
/// by the human, not blind and not paged to the human after a failed takeover; waiting is one waiting on
/// the human (NEEDS: an ask, a prompt or permission, a plan to approve), not held, paged or not (ar-9452).
/// An error when the bar is unset or the sampler is stale (its newest sample older than two cadences), so
/// a dead sampler never reads as clear; under a runners hold that stopped it, the error adds a
/// `source held:` line and `page: low`, so the watch reads held, not red (ar-11648). A run that began
/// before the window reads whole (the sampler's carry, ar-9480), so a bar past BENCH_WINDOW_H can trip.
fn check_now(name: &str, kind: (&str, &str), t: i64) -> Result<String, String> {
    let max = bound(&format!("{name}_session_hours_max"))?;
    let cap = conf::whole("BENCH_GAP_CAP_MIN")?;
    let unread = |e: String| format!("its source cannot be read: {e}");
    let rows = samples(t).map_err(unread)?;
    let newest = rows.iter().map(|r| r.at("epoch").f()).fold(0.0, f64::max);
    if t as f64 - newest > (cap * 60) as f64 {
        let stale = format!(
            "the newest session sample in {} is older than {cap} minutes",
            progress::dir().display()
        );
        return Err(match runners_held(newest, (cap * 60) as f64) {
            Some(held) => format!(
                "{stale}, while a runners hold stops the sampler\n{}{held}\npage: low",
                watch::SOURCE_HELD
            ),
            None => stale,
        });
    }
    let stats = window(&rows, t).map_err(unread)?;
    Ok(scorecard::bottleneck_now(&stats, &max, kind))
}

/// `--check pools`: the line naming each pool whose finished jobs waited a mean past
/// pool_wait_mean_minutes_max, or nothing. A pool under 0.1 job-hours has no row, so it never trips.
fn check_pools(t: i64) -> Result<String, String> {
    let max = bound("pool_wait_mean_minutes_max")?;
    scorecard::bottleneck_pools(&data(t, "pools")?, &max, POOL_WAIT_WINDOW_H)
}

/// One check, or every one with no name: each prints its line; the exit is the worst (2 unreadable over
/// 1 tripped over 0). Each has its own watch and route: fleet-bottleneck runs stalled, fleet-waiting
/// waiting, pool-wait pools (pool capacity is the human's call, ar-5157).
fn check(name: &str) -> i32 {
    let names: &[&str] = match name {
        "" => &["stalled", "waiting", "pools"],
        "stalled" => &["stalled"],
        "waiting" => &["waiting"],
        "pools" => &["pools"],
        _ => {
            io::say("usage: fleet-bench bottleneck --check [stalled|waiting|pools]");
            return 2;
        }
    };
    let t = io::now();
    let one = |c: &&str| {
        let line = match *c {
            "stalled" => check_now(c, STALLED, t),
            "waiting" => check_now(c, WAITING, t),
            _ => check_pools(t),
        };
        match line {
            Ok(line) => {
                io::out(&line);
                i32::from(!line.is_empty())
            }
            Err(e) => {
                io::say(&format!("bottleneck --check {c}: {e}"));
                2
            }
        }
    };
    names.iter().map(one).max().unwrap_or(0)
}

/// `text` printed, or why there is none.
fn print(text: Result<String, String>) -> i32 {
    match text {
        Ok(text) => {
            io::out(&text);
            0
        }
        Err(e) => {
            io::say(&format!("bottleneck: {e}"));
            1
        }
    }
}

/// `fleet-bench bottleneck [--json | --check [stalled|waiting|pools]]`.
pub(super) fn verb(args: &[String]) -> i32 {
    let word = |i: usize| args.get(i).map_or("", String::as_str);
    match word(0) {
        "" => print(section(io::now())),
        "--json" => print(data(io::now(), "all").map(|d| d.to_pretty() + "\n")),
        "--check" => check(word(1)),
        _ => {
            io::say(USAGE);
            2
        }
    }
}

pub(super) fn op(c: &Call) -> Option<i32> {
    (c.op == "bottleneck-section").then(|| print(whole(c, "--now").and_then(section)))
}
