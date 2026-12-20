//! The reds, triage, watch, hold and asks store ops (`fleet-bench store reds-*`, `triage-*`,
//! `watch-*`, `hold-*`, `asks-*`): the flags of reds.sh's, sentinel-watch.sh's and ledger.sh's calls
//! read into reds.rs, triage.rs, watch.rs, holds.rs and ledger.rs, and their text printed.
//! Each reads its flags before stdin, so a wrong call fails at once.
//!
//! The reds ops (reds.sh's math over what it gathered):
//!
//! - `reds-titles`: each red title of the queue items' array on stdin, a newline read as a space,
//!   unique and sorted, one a line: what red_titles hands `notes row parse` and routed_titles
//!   hands `triage-routed`.
//! - `reds-json --live FILE --watch-state DIR --holds FILE --parsed FILE --routed FILE
//!   --quarantined FILE --ledger FILE --moved FILE --rowed FILE --now EPOCH --hold-s SECONDS --samples N`: reds_json's rows,
//!   one compact row a line, from the queue items' array on stdin. `--live` is a file of keys, one
//!   a line; `--holds` the hold records, one a line; `--parsed` `notes row parse`'s line for each
//!   title, in reds-titles' order; `--routed` `<route> TAB <title>` lines, `--quarantined` `<epoch>
//!   TAB <watch>` lines, `--ledger` the PR ledger (pr-ci.jsonl: a PR's merge epoch dates its fix, which
//!   an item's own finish lags; a missing file is none), `--moved` ci_moved's map of a moved repo's old slug
//!   to its new one (a missing or unreadable file is none) and `--rowed` `<id> TAB <lowercased text>` lines of the open or started agent-board
//!   rows; each watch's last trip is read from its `.since` in DIR.
//! - `reds-counts --fix EPOCH --partial RC` and `reds-table --days N --backs B`: those rows, read
//!   on stdin, as the reds KPI lines (`?` for reds_unfixed when RC is not 0) and as cmd_reds' text
//!   (naming each red queued again after B or more closes).
//!
//! The triage ops (reds.sh's helpers fleet-triage calls, triage.rs):
//!
//! - `triage-log-rows --recur N [--state-dir DIR]` and `triage-log-recent --recur N`: of
//!   log_lines' lines on stdin, triage_log_rows' rows (each signature in N or more runs, one of them
//!   among its runner's newest N; one naming its runner's failure why in DIR's activity.log carries
//!   the runner's row as its fault) and log_recent's keys (`runner <name>` and each signature its
//!   newest N runs logged).
//! - `triage-verdict-at --state-dir DIR --key KEY`: runner_verdict_at, the epoch of the newest reading
//!   runner or fix(logs) row KEY rests on: its runner's last-outcome in DIR, or the finish of the newest
//!   run of log_lines' lines on stdin that logged its signature; nothing for any other row or unread.
//! - `triage-unit-rows --gone FILE`: of failed_units' lines on stdin, triage_rows' unit rows, less
//!   the units FILE lists, one a line; `triage-unit-gone`: `<unit> TAB <Result> TAB <why>` for each
//!   unit with nothing left to fix but its failed state.
//! - `triage-red-rows --watch-state DIR --conf-dir DIR --since-file FILE --now EPOCH --gap S
//!   [--keep]`: of the cc:red_now items on stdin, one a line, a row for each with no watch state in
//!   the one DIR and no runner conf in the other, titled with the day FILE says it went red
//!   (`red_since`); `--keep` rewrites FILE, which only a triage pass that files and read its reds
//!   does, and never over a FILE it could not read.
//! - `reds-spent --file FILE --stale-min M`: the reds_spent KPI line; `reds-items`: the queue
//!   items on stdin, one a line, as one compact array.
//! - `triage-watch-since --watch-state DIR --watch W`: the epoch W's `.since` holds when its first
//!   line is all digits, else nothing (a missing file too); exits 1 when the file cannot be read.
//! - `triage-log-lines --state-dir DIR --since EPOCH --err-re ERE [--info-re ERE]`: log_lines'
//!   lines from the proof runs in DIR (each run's range, then each line the err ERE matches and the
//!   info ERE does not, case folded, with its log_norm; no or an empty info ERE skips none);
//!   exits 1 when DIR/runs.jsonl cannot be read.
//! - `triage-routed [--routes FILE] [--unrouted R]`: `<route> TAB <text>` for each text on stdin, one
//!   a line, the first FILE line whose ERE matches routes, else R, else none; no FILE is the
//!   TRIAGE_ROUTES setting.
//! - `triage-settings`: `: "${NAME:=default}"` for each triage setting (routes::SETTINGS), the
//!   defaults fleet-bench evals.
//! - The watch half of the reds, each taking the routes settings plus `--quarantine DIR --prio
//!   WORDS --after S --high-after S --alerts FILE [--off LIST]` (no `--off`: the off projects could
//!   not be read): `triage-watch-rows --now EPOCH` (triage_rows' watch rows), `triage-watch-keys
//!   STATE` (the row key of each watch in STATE) and `triage-watch-tripped W --now EPOCH` (W's trip
//!   epoch once past its patience, else exit 1).
//!
//! The watch reader ops (sentinel-watch.sh's rules, watch.rs); a test exits 0 or 1:
//!
//! - `watch-level MANIFEST STATE_DIR`: the trip's level, no newline; `watch-stale MANIFEST
//!   [LASTRUN [NOW]]`: stale past three intervals; `watch-paused W --watches DIR`.
//! - `watch-uncovered STATE_DIR W --quarantine DIR`: each red line no quarantine cover has;
//!   `watch-quarantined STATE_DIR W [NOW] --quarantine DIR`: an open quarantine covers every red.
//! - `health-rows --parts FILE --tags FILE [--watches DIR --state DIR [--now EPOCH]]`: each part of
//!   the fleet joined to the watches that probe it (findings.rs health_rows); with the dirs, a watch
//!   not read yet on a fresh Sentinel state is PENDING. `health-coverage --rows FILE`:
//!   `fleet-bench health --coverage`'s lines over those rows.
//!
//! The hold ops (hold_reds and hold_streak's math; every merge is `{slug, repo, n, sha, at}`):
//!
//! - `hold-merges`: the merged cleanups' PRs of the queue items' array on stdin, one a line.
//! - `hold-trip-near --since EPOCH --hold-s SECONDS`: of the merges on stdin, the ones a
//!   fleet-liveness trip at EPOCH counts against, one a line.
//! - `hold-trip-record --since EPOCH --watch W`: the trip's hold record over the merges on stdin.
//! - `hold-streak-near --repo R --streak FILE --runs FILE --hold-s SECONDS`: of the merges on
//!   stdin, the ones main's red streak in FILE counts against, each at its push run in `--runs`.
//! - `hold-streaks --stale-hours H`: main's red streaks with a green in the runs array on stdin,
//!   one a line, over the workflows that ran in the H hours before its newest run (`crate::streaks`).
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
    first_at, flags_only, known_flags, number, print, routes_ctx, stdin_bytes, stdin_value,
    stdin_values, text_of, whole, Fail,
};
use super::{board, findings, holds, ledger, reds, routes, triage, watch};
use crate::call::{need, Call};
use crate::json;
use std::path::Path;

/// Runs a reds-*, hold-* or asks-* op or one of triage.rs's or watch.rs's ops; false for any other
/// op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        op if op.starts_with("reds-") => reds_op(c)?,
        op if op.starts_with("hold-") => hold_op(c)?,
        op if op.starts_with("asks-") => asks_op(c)?,
        // by name: the other triage-* and watch-* ops (triage-route, watch-row, ...) are routes.rs's
        "triage-log-rows" | "triage-log-recent" | "triage-verdict-at" | "triage-unit-rows"
        | "triage-unit-gone" | "triage-red-rows" | "triage-watch-since" | "triage-log-lines"
        | "triage-routed" | "triage-settings" => triage_op(c)?,
        "triage-watch-rows" | "triage-watch-keys" | "triage-watch-tripped" => watch_reds_op(c)?,
        "watch-level" | "watch-stale" | "watch-uncovered" | "watch-quarantined"
        | "watch-paused" => watch_op(c)?,
        "health-rows" => op_health(c)?,
        "health-coverage" => op_health_coverage(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The op's words, `min` to `max` of them, after refusing a flag outside `known`.
fn words<'a>(c: &'a Call, min: usize, max: usize, known: &[&str]) -> Result<&'a [String], String> {
    known_flags(c, known)?;
    if c.words.len() < min || c.words.len() > max {
        return Err(format!("{} takes {min} to {max} words", c.op));
    }
    Ok(&c.words)
}

/// An epoch word, now for an empty or missing one (`${3:-$(date +%s)}`).
fn now_word(c: &Call, i: usize) -> Result<i64, String> {
    match c.words.get(i).map(String::as_str) {
        None | Some("") => Ok(crate::clock::now()),
        Some(w) => w.parse().map_err(|_| format!("{}: {w} is no epoch", c.op)),
    }
}

/// A test op's answer as its exit status.
fn status(yes: bool) -> Result<(), Fail> {
    if yes {
        Ok(())
    } else {
        Err(Fail::No)
    }
}

/// The settings the watch half of the reds reads beside the routes ones (reds.sh reds_watch).
const WATCH_REDS_FLAGS: [&str; 6] = [
    "--quarantine",
    "--off",
    "--prio",
    "--after",
    "--high-after",
    "--alerts",
];

/// A watch-reds op's settings and its words, exactly `n` of them; `extra` are the op's own flags.
/// With no `--off` the off projects could not be read.
fn watch_reds<'a>(
    c: &'a Call,
    n: usize,
    extra: &[&str],
) -> Result<(triage::WatchReds, &'a [String]), Fail> {
    let known: Vec<&str> = WATCH_REDS_FLAGS.iter().chain(extra).copied().collect();
    let (ctx, w) = routes_ctx(c, Some(n), &known)?;
    let alerts = need(c, "--alerts")?;
    let alerts = std::fs::read(alerts).map_err(|e| Fail::Read(format!("{alerts}: {e}")))?;
    let reds = triage::WatchReds {
        ctx,
        quarantine: need(c, "--quarantine")?.to_string(),
        off: c.flag("--off").map(str::to_string),
        prio: need(c, "--prio")?
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        after: whole(c, "--after")?,
        high_after: whole(c, "--high-after")?,
        alerts: String::from_utf8_lossy(&alerts).into_owned(),
    };
    Ok((reds, w))
}

/// The watch half of the reds (triage.rs WatchReds).
fn watch_reds_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "triage-watch-rows" => {
            let (reds, _) = watch_reds(c, 0, &["--now"])?;
            reds.rows(whole(c, "--now")?)
        }
        "triage-watch-keys" => {
            let (reds, w) = watch_reds(c, 1, &[])?;
            reds.keys(&w[0])
        }
        "triage-watch-tripped" => {
            let (reds, w) = watch_reds(c, 1, &["--now"])?;
            let since = reds
                .tripped_since(&w[0], whole(c, "--now")?)
                .ok_or(Fail::No)?;
            since + "\n"
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text)
}

/// The watch reader ops (watch.rs): sentinel-watch.sh's rules, each a function there.
fn watch_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "watch-level" => {
            let w = words(c, 2, 2, &[])?;
            print(&watch::trip_level(&w[0], &w[1]))
        }
        "watch-stale" => {
            let w = words(c, 1, 3, &[])?;
            let lastrun = w.get(1).map_or("", String::as_str);
            status(watch::is_stale(&w[0], lastrun, now_word(c, 2)?))
        }
        "watch-uncovered" => {
            let w = words(c, 2, 2, &["--quarantine"])?;
            let lines = watch::uncovered(need(c, "--quarantine")?, &w[0], &w[1]);
            print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
        }
        "watch-quarantined" => {
            let w = words(c, 2, 3, &["--quarantine"])?;
            status(watch::quarantined(
                need(c, "--quarantine")?,
                &w[0],
                &w[1],
                now_word(c, 2)?,
            ))
        }
        "watch-paused" => {
            let w = words(c, 1, 1, &["--watches"])?;
            status(watch::paused(need(c, "--watches")?, &w[0]))
        }
        op => Err(Fail::Usage(format!("no op {op}"))),
    }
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

/// reds-json's `--ledger` and `--moved` files as the merge epoch of each PR and the moved-repo map.
/// A ledger not written yet (a fresh store) is none and so is an unreadable map; any other failure
/// to read the ledger is a fault.
fn ledger_facts(c: &Call) -> Result<(json::Value, json::Value), Fail> {
    let ledger = match std::fs::read(need(c, "--ledger")?) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(Fail::Read(format!("--ledger: {e}"))),
    };
    let moved = std::fs::read(need(c, "--moved")?)
        .ok()
        .and_then(|b| json::parse(&String::from_utf8_lossy(&b)))
        .unwrap_or(json::Value::Obj(Vec::new()));
    let merged_at = reds::merged_at(&String::from_utf8_lossy(&ledger), &moved);
    Ok((merged_at, moved))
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
            "--ledger",
            "--moved",
            "--rowed",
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
    let (merged_at, moved) = ledger_facts(c)?;
    let rowed = reds::rowed(&lines_flag(c, "--rowed")?);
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
        merged_at,
        moved,
        rowed,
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
        "hold-streaks" => {
            flags_only(c, &["--stale-hours"])?;
            let h = number(c, "--stale-hours")?;
            let json::Value::Arr(runs) = stdin_value()? else {
                return Err(Fail::Read("hold-streaks: stdin is no array of runs".into()));
            };
            let live = crate::streaks::live(runs, h).map_err(Fail::Read)?;
            let reds = crate::streaks::streaks(&live);
            let green: Vec<_> = reds
                .into_iter()
                .filter(|s| s.at("green").truthy())
                .collect();
            Ok(lines_of(&green))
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

/// Replace the red since file whole (a temp file renamed over it), so a reader never sees half.
fn keep_since(file: &str, text: &str) -> std::io::Result<()> {
    if let Some(dir) = Path::new(file).parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = format!("{file}.{}.tmp", std::process::id());
    let wrote = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, file));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    wrote
}

/// triage-red-rows: the rows for the cc:red_now items on stdin, each dated from the since file,
/// which `--keep` rewrites after reading it (red_since).
fn red_rows_op(c: &Call) -> Result<String, Fail> {
    flags_only(
        c,
        &[
            "--watch-state",
            "--conf-dir",
            "--since-file",
            "--now",
            "--gap",
            "--keep",
        ],
    )?;
    let (state, confs) = (need(c, "--watch-state")?, need(c, "--conf-dir")?);
    let (file, now, gap) = (
        need(c, "--since-file")?,
        whole(c, "--now")?,
        whole(c, "--gap")?,
    );
    let items = text_of(None)?;
    // only a missing file is empty: rewriting one it could not read would restart every red
    let (prior, keep) = match std::fs::read_to_string(file) {
        Ok(t) => (t, c.flag("--keep").is_some()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (String::new(), c.flag("--keep").is_some())
        }
        Err(e) => {
            super::routes::say(&format!("triage-red-rows: cannot read {file}: {e}"));
            (String::new(), false)
        }
    };
    let (text, since) = triage::red_since(&prior, &items, now, gap);
    if keep {
        if let Err(e) = keep_since(file, &text) {
            // the rows still go out; the next pass dates its reds from then
            super::routes::say(&format!("triage-red-rows: cannot write {file}: {e}"));
        }
    }
    Ok(triage::red_rows(
        &items,
        Path::new(state),
        Path::new(confs),
        &since,
    ))
}

fn triage_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        op @ ("triage-log-rows" | "triage-log-recent") => {
            flags_only(c, &["--recur", "--state-dir"])?;
            let recur = whole::<usize>(c, "--recur")?;
            let logs = triage::logs(&stdin_bytes()?, recur);
            return print(&if op == "triage-log-rows" {
                let norm = watch::Sed::log_norm();
                let sd = c.flag("--state-dir").map(Path::new);
                logs.rows(recur, |r| {
                    sd.map_or_else(Vec::new, |sd| triage::runner_why(sd, r, &norm))
                })
            } else {
                logs.recent(recur)
            });
        }
        "triage-verdict-at" => {
            flags_only(c, &["--state-dir", "--key"])?;
            let (sd, key) = (need(c, "--state-dir")?, need(c, "--key")?);
            return print(&triage::verdict_at(
                Path::new(sd),
                key.as_bytes(),
                &stdin_bytes()?,
            ));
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
        "triage-red-rows" => red_rows_op(c)?,
        "triage-watch-since" => {
            flags_only(c, &["--watch-state", "--watch"])?;
            let (state, w) = (need(c, "--watch-state")?, need(c, "--watch")?);
            let since = triage::watch_since(Path::new(state), w).map_err(Fail::Read)?;
            since.map_or(String::new(), |s| s + "\n")
        }
        "triage-log-lines" => {
            flags_only(c, &["--state-dir", "--since", "--err-re", "--info-re"])?;
            let (sd, since) = (need(c, "--state-dir")?, whole(c, "--since")?);
            let (re, info) = (need(c, "--err-re")?, c.flag("--info-re").unwrap_or(""));
            return print(&triage::log_lines(Path::new(sd), since, re, info).map_err(Fail::Read)?);
        }
        "triage-routed" => {
            flags_only(c, &["--routes", "--unrouted"])?;
            let table = routes::table_at(c.flag("--routes"))?;
            routes::routed(&table, &text_of(None)?, c.flag("--unrouted"))
        }
        "triage-settings" => {
            flags_only(c, &[])?;
            routes::settings_sh()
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

fn op_health(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--parts", "--tags", "--watches", "--state", "--now"])?;
    let (parts, tags) = (need(c, "--parts")?, need(c, "--tags")?);
    let (parts, mut tags) = (text_of(Some(parts))?, text_of(Some(tags))?);
    if let (Some(w), Some(s)) = (c.flag("--watches"), c.flag("--state")) {
        let now = match c.flag("--now") {
            Some(_) => whole(c, "--now")?,
            None => crate::clock::now(),
        };
        tags = findings::pending_tags(&tags, w, s, now);
    }
    print(&findings::health_rows(&parts, &tags))
}

fn op_health_coverage(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows"])?;
    print(&findings::health_coverage(&text_of(Some(need(
        c, "--rows",
    )?))?))
}

#[cfg(test)]
mod tests {
    use super::super::cli::{run, EX_USAGE};
    use crate::call::Call;
    use crate::test_util::{write, Scratch};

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
        assert_eq!(run_args(&["hold-streaks"]), EX_USAGE, "needs --stale-hours");
        assert_eq!(
            run_args(&["hold-streak-record", "--streak", "/s"]),
            EX_USAGE,
            "needs --failed"
        );
    }

    #[test]
    fn the_watch_tests_answer_by_status_and_refuse_a_wrong_call() {
        let s = Scratch::new("cli-watch-ops");
        let d = s.0.display().to_string();
        write(&s.0.join("w/a.yaml.paused"), "");
        assert_eq!(
            run_args(&["watch-paused", "a", "--watches", &format!("{d}/w")]),
            0
        );
        assert_eq!(
            run_args(&["watch-paused", "b", "--watches", &format!("{d}/w")]),
            1
        );
        assert_eq!(
            run_args(&["watch-paused", "a"]),
            EX_USAGE,
            "needs --watches"
        );
        assert_eq!(
            run_args(&["watch-paused", "a", "b", "--watches", "/w"]),
            EX_USAGE
        );
        write(&s.0.join("w/s.yaml"), "interval: 1m\n");
        let m = format!("{d}/w/s.yaml");
        assert_eq!(run_args(&["watch-stale", &m, "1000", "1181"]), 0);
        assert_eq!(run_args(&["watch-stale", &m, "1000", "1180"]), 1);
        assert_eq!(
            run_args(&["watch-stale", &m, ""]),
            1,
            "never polled is not stale"
        );
        assert_eq!(run_args(&["watch-stale", &m, "1000", "soon"]), EX_USAGE);
        assert_eq!(
            run_args(&["watch-quarantined", "/st", "a", "--quarantine", "/none"]),
            1
        );
        assert_eq!(
            run_args(&["watch-level", &m]),
            EX_USAGE,
            "needs the state dir"
        );
        assert_eq!(run_args(&["triage-watch-keys", "TRIP"]), EX_USAGE);
    }

    #[test]
    fn triage_log_lines_needs_the_err_ere_and_takes_no_or_an_empty_info_ere() {
        let s = Scratch::new("cli-log-lines");
        let d = s.0.display().to_string();
        let call = |more: &[&str]| {
            let mut a = vec!["triage-log-lines", "--state-dir", &d, "--since", "0"];
            a.extend_from_slice(more);
            run_args(&a)
        };
        assert_eq!(call(&[]), EX_USAGE);
        assert_eq!(call(&["--err-re", "x"]), 1, "no runs.jsonl");
        assert_eq!(
            call(&["--err-re", "x", "--info-re", ""]),
            1,
            "no runs.jsonl"
        );
    }
}
