//! fleet-bench's native verbs: queue, requests, sources, sizes, startup, churn and inflow (review,
//! sections and prs live in review.rs and prs.rs). Each parses
//! its arguments as the bash `cmd_*` did (the same usage line, exit 2), gathers its inputs here (reads.rs)
//! and has a store op shape them. `fleet-bench --help`-style text stays in the bash entry's header.

use super::io::{self, Cache, Temp};
use super::{conf, reads};
use crate::bench::{sources, sources_read};
use crate::clock;
use crate::front::Verb;
use std::fs;
use std::path::PathBuf;

/// The verbs the front runs itself: every other verb is the bash entry's.
pub const VERBS: &[(&str, Verb)] = &[
    ("queue", queue),
    ("requests", requests),
    ("sources", sources_verb),
    ("sizes", sizes),
    ("startup", startup),
    ("churn", churn),
    ("inflow", inflow),
    ("review", super::review::review),
    ("sections", super::review::sections),
    ("prs", super::prs::prs),
    ("reds", super::reds::reds_verb),
    ("skills", super::reds::skills_verb),
    ("landed", super::reds::landed_verb),
    ("forecast", super::epics_run::forecast_verb),
    ("epics", super::epics_run::epics_verb),
    ("throughput", super::throughput_run::throughput),
];

/// The run's read cache, or the refusal that ends the verb.
fn cache() -> Result<Cache, i32> {
    Cache::open().map_err(|e| {
        io::say(&e);
        1
    })
}

/// `fleet-bench queue [--json]`: agent-queue's stats over BENCH_QUEUE_DAYS days, as the one-line
/// sentence, or with `--json` as the stats.
fn queue(args: &[String]) -> i32 {
    let first = args.first().map_or("", String::as_str);
    if !matches!(first, "" | "--json") {
        io::say("usage: fleet-bench queue [--json]");
        return 2;
    }
    let Ok(days) = conf::whole("BENCH_QUEUE_DAYS") else {
        io::say("BENCH_QUEUE_DAYS is not a whole number");
        return 1;
    };
    let Some(stats) = reads::queue_stats(io::now()) else {
        io::say("agent-queue stats unreadable");
        return 1;
    };
    if first == "--json" {
        io::out(&(stats + "\n"));
        return 0;
    }
    let (rc, text) = io::store(
        &["queue-line".into(), "--days".into(), io::s(days)],
        format!("{stats}\n").as_bytes(),
    );
    io::out(&text);
    rc
}

/// The newest rundown's mtime, else the last BENCH_WINDOW_H hours: where `requests` starts when no `--since` says.
fn since_default(now: i64) -> Result<i64, i32> {
    let window = conf::whole("BENCH_WINDOW_H").map_err(|e| {
        io::say(&e);
        1
    })?;
    let dir = conf::shepherd_dir().map_err(|e| {
        io::say(&e);
        2
    })?;
    let newest = fs::read_dir(dir.join("rundowns"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max();
    Ok(match newest {
        Some(t) => t
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
        None => now - window * 3600,
    })
}

/// `fleet-bench requests [--json] [--since T]`: the human's requests, from the queue, the fleet state
/// document and the ETAs. T defaults to the last rundown, so a finished request is told once.
fn requests(args: &[String]) -> i32 {
    match requests_args(args) {
        Ok((json, since)) => requests_run(json, since),
        Err(rc) => rc,
    }
}

/// `requests`' flags: whether `--json`, and the `--since` time when one is given.
fn requests_args(args: &[String]) -> Result<(bool, Option<i64>), i32> {
    let (mut json, mut since) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--since" => match io::throughput_epoch(it.next().map_or("", String::as_str)) {
                Some(t) => since = Some(t),
                None => return Err(2),
            },
            _ => {
                io::say("usage: fleet-bench requests [--json] [--since T]");
                return Err(2);
            }
        }
    }
    Ok((json, since))
}

/// `requests` once its flags are read: gather the queue, the state file and the ETAs, and print.
fn requests_run(json: bool, since: Option<i64>) -> i32 {
    let t = io::now();
    let since = match since.map_or_else(|| since_default(t), Ok) {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let (rc, items) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    if rc != 0 {
        io::say("the agent queue is unreadable");
        return 1;
    }
    // Done items go back to the oldest live chain as well as to T: an earlier phase holds its report.
    let (rc, first) = io::store(
        &["requests-first".into(), "--since".into(), io::s(since)],
        items.as_bytes(),
    );
    if rc != 0 {
        return 1;
    }
    let Ok(first) = first.trim().parse::<i64>() else {
        return 1;
    };
    let mut done_cmd = io::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    done_cmd.extend(["--since".into(), clock::local_day(first)]);
    let (rc, done) = cache.read(&done_cmd);
    if rc != 0 {
        io::say("the agent queue's done items are unreadable");
        return 1;
    }
    requests_print(since, json, &format!("{items}\n{done}\n"))
}

/// The last step of `requests`: the ETAs of the live sessions and the state file, then `store requests`.
fn requests_print(since: i64, json: bool, items: &str) -> i32 {
    let state = match reads::state_file() {
        Ok(f) => f,
        Err(e) => {
            io::say(&e);
            return 1;
        }
    };
    let (_, etas) = io::store(
        &["eta".into(), "--cells".into()],
        reads::live_now().as_bytes(),
    );
    let (Ok(all), Ok(etas)) = (Temp::new(items.as_bytes()), Temp::new(etas.as_bytes())) else {
        return 1;
    };
    let mut call: Vec<String> = ["requests", "--items"].map(String::from).into();
    call.extend([
        all.arg(),
        "--etas".into(),
        etas.arg(),
        "--since".into(),
        io::s(since),
    ]);
    if agent_core::paths::readable(&state) {
        call.extend(["--state".into(), state.display().to_string()]);
    }
    if json {
        call.push("--json".into());
    }
    let (rc, text) = io::store(&call, b"");
    io::out(&text);
    rc
}

/// `fleet-bench sources [--json]`: every model source, the points it spent and what landed on it.
fn sources_verb(args: &[String]) -> i32 {
    let json = match args.first().map_or("", String::as_str) {
        "" => false,
        "--json" => true,
        _ => {
            io::say("usage: fleet-bench sources [--json]");
            return 2;
        }
    };
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let brief = reads::source_attr(io::now(), &cache)
        .map_err(|e| io::say(&e))
        .ok()
        .and_then(|a| reads::sources_brief(&a));
    let Some(brief) = brief else {
        io::say("the sources are unreadable (claude-acct status)");
        return 1;
    };
    if json {
        io::out(&(brief.to_json() + "\n"));
        return 0;
    }
    match sources::table(&brief) {
        Ok(t) => {
            io::out(&t);
            0
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

/// `fleet-bench sizes [--json|--check]`: the size calibration and per-kind cycle time. `--check` prints
/// the band row and exits 1 when it is inverted, 2 when the closes are unreadable; a thin window (a band
/// under BENCH_SIZES_MIN items) exits 0, unlike startup's blind recorder: a quiet week leaves the rubric
/// unmeasured, not wrong.
fn sizes(args: &[String]) -> i32 {
    let first = args.first().map_or("", String::as_str);
    if !matches!(first, "" | "--json" | "--check") {
        io::say("usage: fleet-bench sizes [--json|--check]");
        return 2;
    }
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let flags: Vec<String> = args.iter().take(1).cloned().collect();
    match reads::sizes_run(io::now(), &flags, &cache) {
        70 => {
            io::say("sizes: the done queue items are unreadable");
            if first == "--check" {
                2
            } else {
                1
            }
        }
        rc => rc,
    }
}

/// `fleet-bench startup [--json|--check]`: Claude Code start times over the last starts.
fn startup(args: &[String]) -> i32 {
    let first = args.first().map_or("", String::as_str);
    if !matches!(first, "" | "--json" | "--check") {
        io::say("usage: fleet-bench startup [--json|--check]");
        return 2;
    }
    let (log, limits) = match (
        conf::startup_log(),
        Temp::new(reads::kpi_limits().as_bytes()),
    ) {
        (Ok(l), Ok(t)) => (l, t),
        (Err(e), _) | (_, Err(e)) => {
            io::say(&e);
            return 2;
        }
    };
    let mut call: Vec<String> = ["startup", "--now"].map(String::from).into();
    call.extend([
        io::s(io::now()),
        "--limits".into(),
        limits.arg(),
        "--starts".into(),
        log.display().to_string(),
    ]);
    if !first.is_empty() {
        call.push(first.into());
    }
    let (rc, text) = io::store(&call, b"");
    io::out(&text);
    rc
}

/// The whole days a `--days` takes: digits, not zero.
fn whole_days(s: &str) -> Option<i64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
        .filter(|n| *n > 0)
}

/// `fleet-bench churn [--days N] [--json|--check]`: agent-runtime's churn a local day, oldest first.
/// `--check` prints nothing when it holds; when filed exceeded closed on each of the last CHURN_RUN_DAYS
/// complete days it prints those days and exits 1.
fn churn(args: &[String]) -> i32 {
    let (days, check, mode) = match churn_args(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    churn_run(days, check, mode)
}

/// `churn`'s flags: the day count as given, whether `--check`, and the store's mode flag.
fn churn_args(args: &[String]) -> Result<(String, bool, &'static str), i32> {
    let (mut days, mut check, mut mode) = (String::from("7"), false, "");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => match it.next() {
                Some(n) => days = n.clone(),
                None => {
                    eprintln!("fleet-bench: --days needs a number");
                    return Err(1);
                }
            },
            "--json" => {
                if !check {
                    mode = "--json";
                }
            }
            "--check" => {
                check = true;
                mode = "--check";
            }
            _ => {
                io::say("usage: fleet-bench churn [--days N] [--json|--check]");
                return Err(2);
            }
        }
    }
    Ok((days, check, mode))
}

/// `churn` once its flags are read: the days checked, the chain record and the merge dates read, and printed.
fn churn_run(days: String, check: bool, mode: &str) -> i32 {
    let Some(mut days) = whole_days(&days) else {
        io::say("churn: --days is a whole number of days");
        return 2;
    };
    let Ok(run_days) = conf::whole("CHURN_RUN_DAYS") else {
        io::say("CHURN_RUN_DAYS is not a whole number");
        return 1;
    };
    if check && days < run_days {
        days = run_days;
    }
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let ingest = reads::ingest_path(&cache);
    if !agent_core::paths::readable(&ingest) {
        io::say(&format!(
            "churn: the chain event log cannot be read ({}, or the lease holder's)",
            conf::get("BENCH_INGEST")
        ));
        return if check { 2 } else { 1 };
    }
    // the dotfiles merge dates: a read that fails reads its KPIs null, never 0
    let (rc, merges) =
        sources_read::read_cached(None, &io::words(&conf::get("BENCH_CHURN_MERGES_CMD")));
    let Ok(merges_file) = Temp::new(merges.as_bytes()) else {
        return 1;
    };
    let mut call: Vec<String> = ["churn", "--now"].map(String::from).into();
    call.extend([
        io::s(io::now()),
        "--days".into(),
        io::s(days),
        "--run-days".into(),
        io::s(run_days),
    ]);
    if !mode.is_empty() {
        call.push(mode.into());
    }
    if rc != 0 {
        call.push("--no-merges".into());
    }
    call.extend([
        "--ingest".into(),
        ingest.display().to_string(),
        "--merges".into(),
        merges_file.arg(),
    ]);
    let (rc, text) = io::store(&call, b"");
    io::out(&text);
    rc
}

/// `fleet-bench inflow [--project P] [--days N] [--json]`: every open agent-lane row of a project
/// attributed to the source that filed it, with each source's arrivals a day and how they ended.
fn inflow(args: &[String]) -> i32 {
    match inflow_args(args) {
        Ok((project, days, json)) => inflow_run(project, days, json),
        Err(rc) => rc,
    }
}

/// `inflow`'s flags: the project, the day count as given and whether `--json`.
fn inflow_args(args: &[String]) -> Result<(String, String, bool), i32> {
    let (mut project, mut days, mut json) = (
        String::from("agent-runtime"),
        conf::get("INFLOW_DAYS"),
        false,
    );
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--project" | "--days" => {
                let Some(v) = it.next() else {
                    eprintln!("fleet-bench: {a} needs a value");
                    return Err(1);
                };
                if a == "--project" {
                    project = v.clone();
                } else {
                    days = v.clone();
                }
            }
            "--json" => json = true,
            _ => {
                io::say("usage: fleet-bench inflow [--project P] [--days N] [--json]");
                return Err(2);
            }
        }
    }
    Ok((project, days, json))
}

/// `inflow` once its flags are read: the board and the chain record read, and printed.
fn inflow_run(project: String, days: String, json: bool) -> i32 {
    let Some(days) = whole_days(&days) else {
        io::say("inflow: --days is a whole number of days");
        return 2;
    };
    let cache = match cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let (_, board) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    let ingest: PathBuf = reads::ingest_path(&cache);
    if !agent_core::paths::readable(&ingest) {
        io::say(&format!(
            "inflow: the chain event log cannot be read ({}, or the lease holder's)",
            conf::get("BENCH_INGEST")
        ));
        return 1;
    }
    let Ok(board) = Temp::new(board.as_bytes()) else {
        return 1;
    };
    let mut call: Vec<String> = ["inflow", "--ingest"].map(String::from).into();
    call.extend([
        ingest.display().to_string(),
        "--board".into(),
        board.arg(),
        "--project".into(),
        project,
        "--days".into(),
        io::s(days),
        "--now".into(),
        io::s(io::now()),
    ]);
    if json {
        call.push("--json".into());
    }
    let (rc, text) = io::store(&call, b"");
    io::out(&text);
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_verb_with_an_argument_it_does_not_take_is_a_usage_error() {
        for verb in [queue, sources_verb, sizes, startup] {
            assert_eq!(verb(&a(&["--nope"])), 2);
        }
        assert_eq!(requests(&a(&["--nope"])), 2);
        assert_eq!(churn(&a(&["--nope"])), 2);
        assert_eq!(inflow(&a(&["--nope"])), 2);
    }

    #[test]
    fn days_are_whole_and_not_zero() {
        assert_eq!(whole_days("14"), Some(14));
        for bad in ["", "0", "-3", "1.5", "x"] {
            assert_eq!(whole_days(bad), None, "{bad}");
        }
        assert_eq!(churn(&a(&["--days", "0"])), 2);
        assert_eq!(inflow(&a(&["--days", "x"])), 2);
    }
}
