//! `fleet-bench throughput`, with its reads; the report's text is throughput_view.rs. The three reads `sample.sh` and
//! `scorecard.sh` share with the report are store ops:
//!
//! - `prom-snapshot --now T [--back N] [--match]`: the cc:* series at T less N sample gaps as
//!   `{metric: {label: value}}`, pretty; `--match` adds hub ci's pool match rows. Exit 1 when unreadable.
//! - `merge-rows --until T [--since S]`: `<project> <merge epoch>` (tab-separated) for each project
//!   sampled since S, default a day before T; `!<project>` for one whose merges cannot be read.
//! - `runs-between --from A --to B`: the run ledger's rows that ended after A and by B.

use super::io;
use super::{conf, review};
use crate::ask::sys::{run, Opt};
use crate::bench::forecast_verbs;
use crate::bench::throughput_view::{self, Reads};
use crate::bench::{board, findings, merges, progress, prom, verbs};
use crate::call::{whole, Call};
use crate::json::{self, Value};
use crate::{clock, schedules};
use agent_core::forge::remote::{self, Hosts};
use agent_core::merge_proof;
use agent_core::prom::HOSTED;
use std::fs;
use std::path::Path;

/// The series a snapshot holds. Only throughput reads cc:pool_done_24h (findings fetches it with the rest
/// and ignores it): it names every pool that ran a job in 24h, one whose jobs ran only on GitHub's runners
/// included, which has no slot row, so it keeps its line (ar-5963).
const METRICS: &str = "cc:host_load1|cc:host_cores|cc:host_cpu_busy_ratio|cc:pool_waiting|cc:pool_busy|cc:pool_slots|cc:pool_oldest_wait_seconds|cc:pool_done_24h";

/// The exporter's own wait quantiles over the jobs finished in 24h, GitHub's runners' as their own pool.
fn queue_waits() -> String {
    format!(r#"label_replace(github_job_queue_seconds, "pool", "{HOSTED}", "hosted", "true")"#)
}

/// `fleet-bench throughput [--from T] [--to T]`.
pub fn throughput(args: &[String]) -> i32 {
    let usage = || {
        io::say("usage: fleet-bench throughput [--from T] [--to T]");
        2
    };
    let (mut from, mut to) = (None, None);
    for pair in args.chunks(2) {
        let [flag, value] = pair else { return usage() };
        let slot = match flag.as_str() {
            "--from" => &mut from,
            "--to" => &mut to,
            _ => return usage(),
        };
        let Some(t) = io::time_arg(value) else {
            return 2;
        };
        *slot = Some(t);
    }
    let live = to.is_none();
    let (from, to) = match forecast_verbs::window(from, to, 7200) {
        Ok(window) => window,
        Err(rc) => return rc,
    };
    let snap = snapshot(to, false).unwrap_or(Value::Null);
    let merges = merge_rows(to, from);
    // a replayed series has no exporter answer
    let queue = conf::get("BENCH_PROM_TSV")
        .is_empty()
        .then(|| agent_core::prom::q(&queue_waits(), Some(&to.to_string())).ok())
        .flatten();
    let queue = queue.and_then(|b| json::parse(&b)).unwrap_or(Value::Null);
    let runs = runs_between(from, to);
    let reads = Reads {
        from: from as f64,
        to: to as f64,
        live,
        snap: &snap,
        merges: &merges,
        runs: runs.as_deref(),
        queue: &queue,
    };
    match throughput_view::text(&reads) {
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

/// cc:pool_match_{slots,busy,runners} per pool and cc:pool_match_labels "<pool>/<label sets>": the slots
/// that can take the jobs the pool has long waited on. A job runs only on a runner holding all its labels
/// (GitHub compares them without case), so a pool's total busy/slots says nothing about a job that fits two
/// of its ten runners (2026-11-05: razer-laptop-unity-pool-1/2 were the only ones that matched while
/// mac-studio slots sat idle). The join is hub_core::ci, the one copy the hub and agent-web draw too; this
/// only asks it, about the newest sample. Empty when nothing waits long: the rule then falls back to the
/// pool's own totals. A failed ask is the row cc:pool_match_unread, so the finding says its match is unread
/// instead of reading as one that matched nothing (2026-11-25: hub ci failed while Prometheus restarted,
/// ar-4653).
fn match_rows() -> String {
    let limits = verbs::kpi_limits_at(Path::new(&conf::get("KPI_THRESHOLDS")));
    let mut argv = io::words(&conf::get("BENCH_CI_MATCH_CMD"));
    argv.push(limits.at("finding_pool_wait_s").to_json());
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    io::command_ok(&argv).unwrap_or_else(|| "cc:pool_match_unread\t-\t1\n".into())
}

/// `metric label value` rows (tab-separated) at `t`, Err when unreadable. BENCH_PROM_TSV is a recorded
/// series (metric, label, epoch, value), so a replay needs no server.
fn prom_rows(t: i64, matched: bool) -> Result<String, String> {
    let file = conf::get("BENCH_PROM_TSV");
    if !file.is_empty() {
        let text = fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
        return Ok(prom::tsv_window(&text, t as f64, findings::SAMPLE_S as f64));
    }
    let at = t.to_string();
    let ask = |query: &str, waiting: bool| -> Result<String, String> {
        let body = agent_core::prom::q(query, Some(&at)).map_err(|_| "prometheus unreadable")?;
        let answer = json::parse(&body).ok_or("prometheus answered no JSON")?;
        prom::result_rows(&answer, waiting)
    };
    let mut rows = ask(&format!("{{__name__=~\"{METRICS}\"}}"), false)?;
    // Which repos' jobs wait in each pool, as "<pool>/<repo>": a starved pool holds only the work
    // that feeds it. Unread, a starved pool names no repos, and whoever reads it must assume all.
    let waiting = format!(
        "count by (pool, repo) ({} (github_actions_job_waiting{{stuck!=\"true\"}}))",
        agent_core::prom::W
    );
    rows += &ask(&waiting, true).unwrap_or_default();
    if matched {
        rows += &match_rows();
    }
    Ok(rows)
}

/// The series at `t` as `{metric: {label: value}}`, Err when unreadable or holding nothing.
fn snapshot(t: i64, matched: bool) -> Result<Value, String> {
    let rows = prom_rows(t, matched)?;
    let rows: Vec<&str> = rows.lines().filter(|l| !l.is_empty()).collect();
    if rows.is_empty() {
        return Err("no series".into());
    }
    prom::snapshot(&rows.join("\n"))
}

/// The repo's PRs merged since `since`, from the PR store: none for a repo the store does not
/// list, whose merges are its commits, and None for a store that cannot be read.
fn merged_prs(path: &str, since: i64) -> Option<Vec<Value>> {
    let (hosts, state) = (Hosts::from_env(), remote::state_dir());
    let Some(key) = remote::checkout_store_key(path, &hosts, &state, &review::map_file()) else {
        return Some(Vec::new());
    };
    let (ss, iso) = (schedules::program(), clock::utc_z(since));
    let got = run(
        &[&ss, "prs", &key, "--state", "merged", "--since", &iso],
        &Opt::quiet(),
    );
    match got.code {
        0 => match json::parse(&got.out)? {
            Value::Arr(prs) => Some(prs),
            _ => None,
        },
        schedules::EX_UNLISTED => Some(Vec::new()),
        _ => None,
    }
}

/// The merges into `path`'s default branch in the time, as epochs (merges::landed); None when the
/// branch cannot be fetched, whose old refs would otherwise read as no merges, or its PRs cannot be read.
fn merges_of(path: &str, since: i64, until: i64) -> Option<Vec<i64>> {
    let (remote, branch) = (merge_proof::env_remote(), merge_proof::env_branch());
    let at = merge_proof::merge_proof_ref(path, &remote, &branch)
        .unwrap_or_else(|| "origin/main".into());
    let (remote, branch) = at.split_once('/').unwrap_or((&at, &at));
    io::command_ok(&[
        "timeout", "30", "git", "-C", path, "fetch", "-q", remote, branch,
    ])?;
    // `--since` stops at the first older commit, and a queue-built head is one; the filter reads past it.
    let from = format!("--since-as-filter={since}");
    let commits = remote::git(
        path,
        &["log", &at, "--first-parent", &from, "--format=%H %ct"],
    )?;
    let prs = merged_prs(path, since)?;
    Some(merges::landed(&prs, branch, &commits, since, until))
}

/// `<project> <merge epoch>` (tab-separated) for each project sampled since `since`. A project whose
/// merges cannot be read is `!<project>`: no repo in the map, a failed fetch, or a PR store
/// that cannot be read. A name the map lacks is an
/// app inside a repo (a bnb-platform worktree resolves to its app) or a progress line written before rows
/// carried their project, a worktree's `<repo>-<slug>`: the longest spelling in the name index it starts
/// with names it, and its merges count under that name (merges.rs). A progress log or map that cannot
/// be read is `!progress` or `!project-map`, never no merges.
fn merge_rows(until: i64, since: i64) -> String {
    let file = conf::get("BENCH_MERGES_TSV");
    if !file.is_empty() {
        return fs::read_to_string(file).unwrap_or_default();
    }
    let log = progress::Log::at(&progress::dir());
    if !log.has() {
        return String::new();
    }
    let map = fs::read_to_string(review::map_file())
        .ok()
        .and_then(|text| {
            let index = project_map::Registry::parse(&text)?;
            let index = index
                .spellings()
                .map(|(spelling, key)| (spelling.to_string(), Value::Str(key.to_string())))
                .collect();
            Some((json::parse(&text)?, Value::Obj(index)))
        });
    let Some((map, index)) = map else {
        return "!project-map\n".into();
    };
    let checkouts = board::values_in(&log.cat(since), "progress")
        .and_then(|rows| merges::merge_paths(since, &map, &index, &rows));
    let checkouts = match checkouts {
        Ok(checkouts) => checkouts,
        Err(e) => {
            io::say(&e);
            return "!progress\n".into();
        }
    };
    let mut out = String::new();
    for (project, path) in checkouts {
        match (!path.is_empty())
            .then(|| merges_of(&path, since, until))
            .flatten()
        {
            Some(epochs) => {
                for epoch in epochs {
                    out += &format!("{project}\t{epoch}\n");
                }
            }
            None => out += &format!("!{project}\n"),
        }
    }
    out
}

/// The run ledger's rows that ended after `from` and by `to`; None when the ledger cannot be read.
fn runs_between(from: i64, to: i64) -> Option<String> {
    let text = fs::read(conf::get("BENCH_RUNS_TSV")).ok()?;
    let ended = |line: &&str| {
        let first = line.split('\t').next().unwrap_or_default();
        first
            .trim()
            .parse::<f64>()
            .is_ok_and(|e| e > from as f64 && e <= to as f64)
    };
    let text = String::from_utf8_lossy(&text);
    let rows = text.lines().filter(ended);
    Some(rows.map(|l| format!("{l}\n")).collect())
}

fn op_snapshot(c: &Call) -> Result<i32, String> {
    let back: i64 = match c.flag("--back") {
        Some(_) => whole(c, "--back")?,
        None => 0,
    };
    let t = whole::<i64>(c, "--now")? - back * findings::SAMPLE_S;
    let Ok(snap) = snapshot(t, c.flag("--match").is_some()) else {
        return Ok(1);
    };
    io::out(&(snap.to_pretty() + "\n"));
    Ok(0)
}

fn op_merges(c: &Call) -> Result<i32, String> {
    let until: i64 = whole(c, "--until")?;
    let since = match c.flag("--since") {
        Some(_) => whole(c, "--since")?,
        None => until - 86400,
    };
    io::out(&merge_rows(until, since));
    Ok(0)
}

fn op_runs(c: &Call) -> Result<i32, String> {
    let runs = runs_between(whole(c, "--from")?, whole(c, "--to")?);
    io::out(&runs.unwrap_or_default());
    Ok(0)
}

/// The op's exit code, or None for an op that is not one of these.
pub fn op(c: &Call) -> Option<i32> {
    let run: fn(&Call) -> Result<i32, String> = match c.op.as_str() {
        "prom-snapshot" => op_snapshot,
        "merge-rows" => op_merges,
        "runs-between" => op_runs,
        _ => return None,
    };
    Some(run(c).unwrap_or_else(|e| {
        io::say(&format!("store: {e}"));
        2
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scorecards_bash_names_the_hosted_pool_the_same() {
        // Read as the test runs: an include_str! would make it an input of every binary built from here.
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fleet-bench/lib/scorecard.sh");
        let bash = std::fs::read_to_string(p).unwrap();
        let line = format!(r#"POOL_HOSTED='"pool", "{HOSTED}", "hosted", "true"'"#);
        assert!(bash.contains(&line), "scorecard.sh lacks {line}");
    }
}
