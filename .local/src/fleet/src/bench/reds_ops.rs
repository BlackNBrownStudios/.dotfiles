//! The reds, triage, hold and asks store ops (`fleet-bench store reds-*`, `triage-*`, `hold-*`,
//! `asks-*`): the flags of reds.sh's and ledger.sh's calls read into reds.rs, triage.rs, holds.rs and
//! ledger.rs, and their text printed.
//! Each reads its flags before stdin, so a wrong call fails at once.
//!
//! The reds ops (reds.sh's math over what it gathered):
//!
//! - `reds-titles`: each red title of the queue items' array on stdin, a newline read as a space,
//!   unique and sorted, one a line: what red_titles hands `notes row parse` and routed_titles
//!   hands triage_line.
//! - `reds-json --live FILE --watch-state DIR --holds FILE --parsed FILE --routed FILE
//!   --quarantined FILE --now EPOCH --hold-s SECONDS --samples N`: reds_json's rows, one compact
//!   row a line, from the queue items' array on stdin. `--live` is a file of keys, one a line;
//!   `--holds` the hold records, one a line; `--parsed` `notes row parse`'s line for each title, in
//!   reds-titles' order; `--routed` `<route> TAB <title>` lines and `--quarantined` `<epoch> TAB
//!   <watch>` lines; each watch's last trip is read from its `.since` in DIR.
//! - `reds-counts --fix EPOCH --partial RC` and `reds-table --days N --backs B`: those rows, read
//!   on stdin, as the reds KPI lines (`?` for reds_unfixed when RC is not 0) and as cmd_reds' text
//!   (naming each red queued again after B or more closes).
//!
//! The triage ops (reds.sh's helpers fleet-triage calls, triage.rs):
//!
//! - `triage-log-rows --recur N` and `triage-log-recent --recur N`: of log_lines' lines on stdin,
//!   triage_log_rows' rows (each signature in N or more runs, one of them among its runner's newest
//!   N) and log_recent's keys (`runner <name>` and each signature its newest N runs logged).
//! - `triage-unit-rows --gone FILE`: of failed_units' lines on stdin, triage_rows' unit rows, less
//!   the units FILE lists, one a line; `triage-unit-gone`: `<unit> TAB <Result> TAB <why>` for each
//!   unit with nothing left to fix but its failed state.
//! - `triage-red-rows --watch-state DIR --conf-dir DIR`: of the cc:red_now items on stdin, one a
//!   line, a row for each with no watch state in the one DIR and no runner conf in the other.
//! - `reds-spent --file FILE --stale-min M`: the reds_spent KPI line; `reds-items`: the queue
//!   items on stdin, one a line, as one compact array.
//! - `triage-watch-since --watch-state DIR --watch W`: the epoch W's `.since` holds when its first
//!   line is all digits, else nothing (a missing file too); exits 1 when the file cannot be read.
//!
//! The hold ops (hold_reds and hold_streak's math; every merge is `{slug, repo, n, sha, at}`):
//!
//! - `hold-merges`: the merged cleanups' PRs of the queue items' array on stdin, one a line.
//! - `hold-trip-near --since EPOCH --hold-s SECONDS`: of the merges on stdin, the ones a
//!   fleet-liveness trip at EPOCH counts against, one a line.
//! - `hold-trip-record --since EPOCH --watch W`: the trip's hold record over the merges on stdin.
//! - `hold-streak-near --repo R --streak FILE --runs FILE --hold-s SECONDS`: of the merges on
//!   stdin, the ones main's red streak in FILE counts against, each at its push run in `--runs`.
//! - `hold-streak-hits --streak FILE`: of the merges on stdin, those after the streak's last green.
//! - `hold-streak-record --streak FILE --failed TEXT`: the streak's hold record over the merges
//!   on stdin.
//!
//! The asks ops read ask_rows' array on stdin:
//!
//! - `asks-page --last TEXT`: the digest page, the sessions sampled at TEXT.
//! - `asks-line --top K --max N`: the one plain line, the first K asks that fit in N codepoints.
//! - `asks-counts --stale-days D`: the ledger's asks_pending and asks_stale lines.

use super::cli::{
    first_at, flags_only, need, number, print, stdin_bytes, stdin_value, stdin_values, text_of,
    whole, Fail,
};
use super::{board, holds, ledger, reds, triage};
use crate::call::Call;
use crate::json;
use std::path::Path;

/// Runs a reds-*, hold-* or asks-* op or one of triage.rs's ops; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        op if op.starts_with("reds-") => reds_op(c)?,
        op if op.starts_with("hold-") => hold_op(c)?,
        op if op.starts_with("asks-") => asks_op(c)?,
        // by name: the other triage-* ops (triage-route, -lookup, ...) are routes.rs's
        "triage-log-rows" | "triage-log-recent" | "triage-unit-rows" | "triage-unit-gone"
        | "triage-red-rows" | "triage-watch-since" => triage_op(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The lines of the file a flag names, empty ones left out (`jq -Rs 'split("\n")'` less "").
fn lines_flag(c: &Call, flag: &str) -> Result<Vec<String>, Fail> {
    let f = need(c, flag)?;
    let b = std::fs::read(f).map_err(|e| Fail::Read(format!("{f}: {e}")))?;
    let text = String::from_utf8_lossy(&b);
    Ok(text
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// reds-json: reds_json's rows from the items on stdin and what reds.sh gathered.
fn reds_json(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--live",
            "--watch-state",
            "--holds",
            "--parsed",
            "--routed",
            "--quarantined",
            "--now",
            "--hold-s",
            "--samples",
        ],
    )?;
    let (now, hold_s, samples) = (
        whole::<i64>(c, "--now")?,
        number(c, "--hold-s")?,
        number(c, "--samples")?,
    );
    // the files before stdin, so a wrong path fails before the queue is read; --parsed whole,
    // not by lines_flag, as its lines go with the titles by place
    let parse =
        std::fs::read(need(c, "--parsed")?).map_err(|e| Fail::Read(format!("--parsed: {e}")))?;
    let live = lines_flag(c, "--live")?;
    let holds = board::values(Path::new(need(c, "--holds")?)).map_err(Fail::Read)?;
    let (routed, quarantined) = (lines_flag(c, "--routed")?, lines_flag(c, "--quarantined")?);
    let watches = reds::watch_trips(Path::new(need(c, "--watch-state")?));
    let items = stdin_value()?;
    let titles = reds::titles(&items).map_err(Fail::Read)?;
    let f = reds::Facts {
        live,
        watches,
        holds: json::Value::Arr(holds),
        parsed: reds::parsed(&titles, &String::from_utf8_lossy(&parse)).map_err(Fail::Read)?,
        alerted: reds::routed(&routed),
        quarantined: reds::quarantined(&quarantined),
        now: now as f64,
        hold_s,
        samples,
    };
    let rows = reds::rows(&items, &f).map_err(Fail::Read)?;
    print(&lines_of(&rows))
}

fn reds_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "reds-json" => return reds_json(c),
        "reds-titles" => {
            flags_only(c, &[])?;
            reds::titles(&stdin_value()?).map(|ts| ts.iter().map(|t| t.clone() + "\n").collect())
        }
        "reds-spent" => {
            flags_only(c, &["--file", "--stale-min"])?;
            let (file, m) = (need(c, "--file")?, whole::<u64>(c, "--stale-min")?);
            Ok(triage::reds_spent(
                Path::new(file),
                m,
                std::time::SystemTime::now(),
            ))
        }
        "reds-items" => {
            flags_only(c, &[])?;
            Ok(json::Value::Arr(stdin_values()?).to_json() + "\n")
        }
        "reds-counts" => {
            flags_only(c, &["--fix", "--partial"])?;
            let (fix, rc) = (whole::<i64>(c, "--fix")?, whole::<i32>(c, "--partial")?);
            reds::counts(&stdin_values()?, fix as f64, rc != 0)
        }
        "reds-table" => {
            flags_only(c, &["--days", "--backs"])?;
            let backs = number(c, "--backs")?;
            // printed only, as the jq's --arg was: cmd_reds checked it is a whole number
            reds::table(&stdin_values()?, need(c, "--days")?, backs)
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text.map_err(Fail::Read)?)
}

/// One compact value a line.
fn lines_of(vs: &[json::Value]) -> String {
    vs.iter().map(|v| v.to_json() + "\n").collect()
}

fn hold_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "hold-merges" => {
            flags_only(c, &[])?;
            holds::merges(&stdin_value()?).map(|ms| lines_of(&ms))
        }
        "hold-trip-near" => {
            flags_only(c, &["--since", "--hold-s"])?;
            let (since, h) = (whole::<i64>(c, "--since")?, number(c, "--hold-s")?);
            holds::near_trip(&stdin_values()?, since as f64, h).map(|vs| lines_of(&vs))
        }
        "hold-trip-record" => {
            flags_only(c, &["--since", "--watch"])?;
            let (since, watch) = (whole::<i64>(c, "--since")?, need(c, "--watch")?);
            Ok(holds::trip_record(since, watch, stdin_values()?).to_json() + "\n")
        }
        "hold-streak-near" => {
            flags_only(c, &["--repo", "--streak", "--runs", "--hold-s"])?;
            let (repo, h) = (need(c, "--repo")?, number(c, "--hold-s")?);
            let (streak, runs) = (first_at(c, "--streak")?, first_at(c, "--runs")?);
            holds::near_streak(&stdin_values()?, &streak, &runs, repo, h).map(|vs| lines_of(&vs))
        }
        "hold-streak-hits" => {
            flags_only(c, &["--streak"])?;
            let streak = first_at(c, "--streak")?;
            holds::since_green(&stdin_values()?, &streak).map(|vs| lines_of(&vs))
        }
        "hold-streak-record" => {
            flags_only(c, &["--streak", "--failed"])?;
            let failed = need(c, "--failed")?;
            let streak = first_at(c, "--streak")?;
            holds::streak_record(&streak, failed, stdin_values()?).map(|v| v.to_json() + "\n")
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text.map_err(Fail::Read)?)
}

fn triage_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        op @ ("triage-log-rows" | "triage-log-recent") => {
            flags_only(c, &["--recur"])?;
            let recur = whole::<usize>(c, "--recur")?;
            let logs = triage::logs(&stdin_bytes()?, recur);
            return print(&if op == "triage-log-rows" {
                logs.rows(recur)
            } else {
                logs.recent(recur)
            });
        }
        "triage-unit-rows" => {
            flags_only(c, &["--gone"])?;
            let gone = lines_flag(c, "--gone")?;
            triage::unit_rows(&text_of(None)?, &gone.iter().map(String::as_str).collect())
        }
        "triage-unit-gone" => {
            flags_only(c, &[])?;
            triage::units_gone(&text_of(None)?)
        }
        "triage-red-rows" => {
            flags_only(c, &["--watch-state", "--conf-dir"])?;
            let (state, confs) = (need(c, "--watch-state")?, need(c, "--conf-dir")?);
            triage::red_rows(&text_of(None)?, Path::new(state), Path::new(confs))
        }
        "triage-watch-since" => {
            flags_only(c, &["--watch-state", "--watch"])?;
            let (state, w) = (need(c, "--watch-state")?, need(c, "--watch")?);
            let since = triage::watch_since(Path::new(state), w).map_err(Fail::Read)?;
            since.map_or(String::new(), |s| s + "\n")
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text)
}

fn asks_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "asks-page" => {
            flags_only(c, &["--last"])?;
            let last = need(c, "--last")?;
            ledger::page(&stdin_value()?, last)
        }
        "asks-line" => {
            flags_only(c, &["--top", "--max"])?;
            let (top, max) = (whole::<usize>(c, "--top")?, number(c, "--max")?);
            ledger::line(&stdin_value()?, top, max)
        }
        "asks-counts" => {
            flags_only(c, &["--stale-days"])?;
            let d = number(c, "--stale-days")?;
            ledger::counts(&stdin_value()?, d)
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text.map_err(Fail::Read)?)
}

#[cfg(test)]
mod tests {
    use super::super::cli::{run, EX_USAGE};
    use crate::call::Call;

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_routes_triage_op_is_left_to_routes() {
        for op in [
            "triage-route",
            "triage-lookup",
            "triage-coverage",
            "triage-owned-closed",
        ] {
            let c = Call::parse(&[op.to_string()], &[]).unwrap();
            assert!(matches!(super::op(&c), Ok(false)), "{op} is routes.rs's");
        }
    }

    #[test]
    fn a_reds_or_hold_op_checks_its_flags_before_it_reads_stdin() {
        assert_eq!(run_args(&["reds-titles", "x"]), EX_USAGE);
        assert_eq!(run_args(&["reds-json", "--watches", "/f"]), EX_USAGE);
        assert_eq!(run_args(&["hold-merges", "x"]), EX_USAGE);
        let trip = ["hold-trip-near", "--since", "1"];
        assert_eq!(run_args(&trip), EX_USAGE, "needs --hold-s");
        assert_eq!(
            run_args(&[&trip[..], &["--hold-s", "1", "--repo", "r"]].concat()),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["hold-trip-record", "--since", "x", "--watch", "w"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["hold-trip-record", "--since", "1"]),
            EX_USAGE,
            "needs --watch"
        );
        assert_eq!(
            run_args(&["hold-streak-near", "--hold-s", "1"]),
            EX_USAGE,
            "needs --repo"
        );
        assert_eq!(run_args(&["hold-streak-hits"]), EX_USAGE, "needs --streak");
        assert_eq!(
            run_args(&["hold-streak-record", "--streak", "/s"]),
            EX_USAGE,
            "needs --failed"
        );
    }
}
