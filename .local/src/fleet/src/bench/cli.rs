//! `fleet-bench store <op> ...`: the readers core.sh calls (its `bench_store`) until the verbs that
//! call them are ported. Not a user verb. A call the op does not know exits EX_USAGE; a store the
//! op cannot read exits 1 with nothing printed, as the jq it replaced failed.
//!
//! - `outcomes-newest --dir DIR [--rows FILE]`: the newest outcome line of each session in
//!   `DIR/*/*.jsonl`, one a line, sorted by session id; with `--rows`, only the sessions the JSON
//!   values in FILE name.
//! - `board-json --cache DIR --oldest N --now EPOCH`: board's report over the files board_reads wrote
//!   in DIR, as `jq` prints it.
//! - `board-table --oldest N` and `board-vs --before FILE`: that report, read on stdin, as text.
//! - `board-tree --feed FILE --items FILE --now EPOCH`: every open row of both lanes as epic trees.
//! - The red routes (routes.rs), each taking the settings routes.sh passes (`--routes --watches
//!   --state --skills --system-skills --alert-watch --notes --key-ere --reserved-ere`):
//!   `watch-row W`, `watch-fault W`, `watch-title W SINCE`,
//!   `triage-route` (rows on stdin), `triage-lookup KEY...`, `triage-coverage --agents DIR`; and
//!   with none of them, `watch-key TITLE` and `triage-owned-closed --pairs LINES` (the feed on stdin).
//!
//! The kpi ops read the rows kpi_json slurped: `--outcomes`, `--ci`, `--canary` and `--tokens`, each a
//! file of JSON values.
//!
//! - `kpi-json <rows> --at EPOCH --counts FILE --limits FILE --live FILE --live-keys LIST
//!   --owner-keys LIST --counted-keys LIST`: kpi_json's object, as `jq` prints it, from the ledger
//!   counts, the thresholds and the live KPIs, each a JSON object in its file.
//! - `kpi-table --days N`: that object, read on stdin, as kpi's table.
//! - `kpi-trend <rows> --at EPOCH --days N`: one compact row a day, each ending in `at`.
//! - `kpi-effect <rows> --at EPOCH --compare EPOCH --days N --now EPOCH --flat X --ref TEXT
//!   [--text]`: effect's JSON, compact, or with `--text` its table.
//!
//! The flow ops read the session samples (`--rows`, a file of progress rows, as progress_cat
//! prints them):
//!
//! - `flow --rows FILE --from EPOCH --to EPOCH [--hourly] [--text]`: phases in against phases out
//!   over the window, compact JSON (`hourly` only with `--hourly`), or with `--text` flow's lines.
//! - `vs --rows FILE --baseline FILE --now EPOCH [--text]`: the frozen forecast in FILE against
//!   what the fleet did since, compact JSON or with `--text` its lines.
//! - `forecast-scores --rows FILE --todo FILE --now EPOCH --horizon HOURS`: one compact score a
//!   line for each frozen forecast in FILE that resolved.
//!
//! The reds ops (reds.sh's math over what it gathered):
//!
//! - `reds-titles`: each red title of the queue items' array on stdin, a newline read as a space,
//!   unique and sorted, one a line: what red_titles hands `notes row parse` and routed_titles
//!   hands `triage-routed`.
//! - `reds-json --live FILE --watch-state DIR --holds FILE --parsed FILE --routed FILE
//!   --quarantined FILE --now EPOCH --hold-s SECONDS --samples N`: reds_json's rows, one compact
//!   row a line, from the queue items' array on stdin. `--live` is a file of keys, one a line;
//!   `--holds` the hold records, one a line; `--parsed` `notes row parse`'s line for each title, in
//!   reds-titles' order; `--routed` `<route> TAB <title>` lines and `--quarantined` `<epoch> TAB
//!   <watch>` lines; each watch's last trip is read from its `.since` in DIR.
//! - `reds-counts --fix EPOCH --partial RC` and `reds-table --days N`: those rows, read on stdin,
//!   as the reds KPI lines (`?` for reds_unfixed when RC is not 0) and as cmd_reds' text.
//!
//! The triage ops (reds.sh's helpers fleet-triage calls, src/bench/triage.rs):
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
//! - `triage-watch-since --watch-state DIR --watch W`: the epoch W's `.since` holds when its first line
//!   is all digits, else nothing (a missing file too); exits 1 when the file cannot be read.
//! - `triage-log-lines --state-dir DIR --since EPOCH --err-re ERE`: log_lines' lines from the proof
//!   runs in DIR (each run's range, then each line ERE matches, case folded, with its log_norm);
//!   exits 1 when DIR/runs.jsonl cannot be read.
//! - `triage-routed [--routes FILE] [--unrouted R]`: `<route> TAB <text>` for each text on stdin, one
//!   a line, the first FILE line whose ERE matches routes (triage_line), else R, else none; no FILE
//!   is the TRIAGE_ROUTES setting.
//! - `triage-settings`: `: "${NAME:=default}"` for each triage setting (routes::SETTINGS), the
//!   defaults fleet-bench evals.
//! - The watch half of the reds, each taking the routes settings plus `--quarantine DIR --prio
//!   WORDS --after S --high-after S --alerts FILE [--off LIST]` (no `--off`: the off projects could
//!   not be read): `triage-watch-rows --now EPOCH` (triage_rows' watch rows), `triage-watch-keys
//!   STATE` (the row key of each watch in STATE) and `triage-watch-tripped W --now EPOCH` (W's trip
//!   epoch once past its patience, else exit 1).
//!
//! The watch reader ops (sentinel-watch.sh's rules, src/bench/watch.rs); a test exits 0 or 1:
//!
//! - `watch-level MANIFEST STATE_DIR`: the trip's level, no newline; `watch-stale MANIFEST
//!   [LASTRUN [NOW]]`: stale past three intervals; `watch-paused W --watches DIR`.
//! - `watch-uncovered STATE_DIR W --quarantine DIR`: each red line no quarantine cover has;
//!   `watch-quarantined STATE_DIR W [NOW] --quarantine DIR`: an open quarantine covers every red.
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
//! Each reads its flags before stdin, so a wrong call fails at once.
//!
//! The asks ops read ask_rows' array on stdin:
//!
//! - `asks-page --last TEXT`: the digest page, the sessions sampled at TEXT.
//! - `asks-line --top K --max N`: the one plain line, the first K asks that fit in N codepoints.
//! - `asks-counts --stale-days D`: the ledger's asks_pending and asks_stale lines.

use super::{board, flow, holds, kpi, ledger, outcomes, reds, routes, triage, watch};
use crate::call::Call;
use crate::json;
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

enum Fail {
    Usage(String),
    Read(String),
    /// A test op's false: exit 1, saying nothing (sentinel-watch.sh's predicates).
    No,
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::Usage(e)
    }
}

/// Refuses a word, or a flag outside `known` (a free function: `Call`'s methods are one namespace
/// across every tool's cli).
fn flags_only(c: &Call, known: &[&str]) -> Result<(), String> {
    if let Some(w) = c.words.first() {
        return Err(format!("{}: no word {w}", c.op));
    }
    no_flag(c, known)
}

/// Refuses a flag outside `known`.
fn no_flag(c: &Call, known: &[&str]) -> Result<(), String> {
    match c.flags.iter().find(|(k, _)| !known.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("{}: no flag {k}", c.op)),
        None => Ok(()),
    }
}

fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or_else(|| format!("{} needs {flag}", c.op))
}

fn whole<T: std::str::FromStr>(c: &Call, flag: &str) -> Result<T, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

/// stdin's text, a bad byte read as U+FFFD, as jq reads it.
fn stdin_text() -> Result<String, Fail> {
    Ok(String::from_utf8_lossy(&stdin_bytes()?).into_owned())
}

/// The one JSON value on stdin (a board report).
fn stdin_value() -> Result<json::Value, Fail> {
    json::stream(&stdin_text()?)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
        .ok_or_else(|| Fail::Read("stdin holds no JSON".into()))
}

/// Every JSON value on stdin, as `jq -s` slurps them.
fn stdin_values() -> Result<Vec<json::Value>, Fail> {
    json::stream(&stdin_text()?)
        .map(|r| r.map(|(v, _)| v))
        .collect::<Result<_, _>>()
        .map_err(|_| Fail::Read("stdin is not JSON".into()))
}

/// The settings every routes op but watch-key and triage-owned-closed reads.
const ROUTE_FLAGS: [&str; 9] = [
    "--routes",
    "--watches",
    "--state",
    "--skills",
    "--system-skills",
    "--alert-watch",
    "--notes",
    "--key-ere",
    "--reserved-ere",
];

/// A routes op's settings and its words, exactly `n` of them (any number for `None`); `extra` are
/// the op's own flags.
fn routes_ctx<'a>(
    c: &'a Call,
    n: Option<usize>,
    extra: &[&str],
) -> Result<(routes::Ctx, &'a [String]), String> {
    no_flag(
        c,
        &ROUTE_FLAGS.iter().chain(extra).copied().collect::<Vec<_>>(),
    )?;
    if let Some(n) = n.filter(|&n| n != c.words.len()) {
        return Err(format!("{} takes {n} words", c.op));
    }
    let ctx = routes::Ctx::new(
        need(c, "--routes")?,
        need(c, "--watches")?,
        need(c, "--state")?,
        need(c, "--skills")?,
        whole(c, "--system-skills")?,
        need(c, "--alert-watch")?,
        need(c, "--notes")?,
        need(c, "--key-ere")?,
        need(c, "--reserved-ere")?,
    );
    Ok((ctx, &c.words))
}

/// The op's words, `min` to `max` of them, after refusing a flag outside `known`.
fn words<'a>(c: &'a Call, min: usize, max: usize, known: &[&str]) -> Result<&'a [String], String> {
    no_flag(c, known)?;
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

/// A line of text, or nothing for none.
fn line(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    }
}

fn print(text: &str) -> Result<(), Fail> {
    print_bytes(text.as_bytes())
}

fn print_bytes(bytes: &[u8]) -> Result<(), Fail> {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(|e| Fail::Read(format!("stdout: {e}")))
}

/// stdin's bytes, as awk and sed read a log that need not be UTF-8.
fn stdin_bytes() -> Result<Vec<u8>, Fail> {
    let mut b = Vec::new();
    std::io::stdin()
        .read_to_end(&mut b)
        .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
    Ok(b)
}

fn dispatch(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "outcomes-newest" => {
            flags_only(c, &["--dir", "--rows"])?;
            let dir = c
                .flag("--dir")
                .ok_or_else(|| "outcomes-newest needs --dir".to_string())?;
            let only = match c.flag("--rows") {
                Some(f) => Some(outcomes::ids(Path::new(f)).map_err(Fail::Read)?),
                None => None,
            };
            let files = outcomes::files(Path::new(dir)).map_err(Fail::Read)?;
            let rows = outcomes::newest(&files, only.as_ref()).map_err(Fail::Read)?;
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            for text in rows.values() {
                let _ = out.write_all(text.as_bytes());
                let _ = out.write_all(b"\n");
            }
        }
        "board-json" => {
            flags_only(c, &["--cache", "--oldest", "--now"])?;
            let (oldest, t) = (whole::<usize>(c, "--oldest")?, whole::<i64>(c, "--now")?);
            let reads = board::Reads::load(Path::new(need(c, "--cache")?)).map_err(Fail::Read)?;
            let r = board::report(&reads, t, oldest).map_err(Fail::Read)?;
            print(&(r.to_pretty() + "\n"))?;
        }
        "board-table" => {
            flags_only(c, &["--oldest"])?;
            let oldest = whole::<usize>(c, "--oldest")?;
            print(&board::table(&stdin_value()?, oldest))?;
        }
        "board-vs" => {
            flags_only(c, &["--before"])?;
            let before = board::first(Path::new(need(c, "--before")?)).map_err(Fail::Read)?;
            print(&board::vs(&before, &stdin_value()?))?;
        }
        "board-tree" => {
            flags_only(c, &["--feed", "--items", "--now"])?;
            let t = whole::<i64>(c, "--now")?;
            let feed = board::first(Path::new(need(c, "--feed")?)).map_err(Fail::Read)?;
            let items = board::first(Path::new(need(c, "--items")?)).map_err(Fail::Read)?;
            print(&board::tree(&feed, &items, t))?;
        }
        "flow" => flow_cmd(c)?,
        "vs" => vs_cmd(c)?,
        "forecast-scores" => scores_cmd(c)?,
        op if op.starts_with("kpi-") => kpi_op(c)?,
        op if op.starts_with("reds-") => reds_op(c)?,
        op if op.starts_with("asks-") => asks_op(c)?,
        op if op.starts_with("hold-") => hold_op(c)?,
        op if op.starts_with("triage-") => triage_op(c)?,
        op if op.starts_with("watch-") => watch_op(c)?,
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

const ROWS: [&str; 4] = ["--outcomes", "--ci", "--canary", "--tokens"];

/// The kpi ops' rows, after refusing any flag but those and `known`.
fn kpi_rows(c: &Call, known: &[&str]) -> Result<kpi::Rows, Fail> {
    flags_only(c, &[&ROWS[..], known].concat())?;
    let [o, ci, k, tk] = ROWS.map(|f| need(c, f).map(Path::new));
    kpi::Rows::load(o?, ci?, k?, tk?).map_err(Fail::Read)
}

/// The first JSON value of the file a flag names (a value too big for one argv entry).
fn json_flag(c: &Call, flag: &str) -> Result<json::Value, Fail> {
    board::first(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// kpi-json: the windows graded against the live object, the thresholds and the counted-now keys.
fn kpi_json(c: &Call) -> Result<(), Fail> {
    let keys = ["--live-keys", "--owner-keys", "--counted-keys"];
    let files = ["--counts", "--limits", "--live"];
    flags_only(c, &[&ROWS[..], &files, &keys, &["--at"]].concat())?;
    let t = whole(c, "--at")?;
    let [live_keys, owner_keys, counted_keys] = keys.map(|k| need(c, k).map(String::from));
    let (live_keys, owner_keys, counted_keys) = (live_keys?, owner_keys?, counted_keys?);
    let [counts, limits, live] = files.map(|f| json_flag(c, f));
    let g = kpi::Grade {
        live: live?,
        limits: limits?,
        counts: counts?,
        live_keys,
        owner_keys,
        counted_keys,
    };
    let rows = kpi_rows(c, &[&files[..], &keys, &["--at"]].concat())?;
    print(&(kpi::report(&rows, t, &g).to_pretty() + "\n"))
}

/// kpi-effect: one KPI before and after a reference time, as JSON or, with `--text`, a line.
fn kpi_effect(c: &Call) -> Result<(), Fail> {
    let known = [
        "--at",
        "--compare",
        "--days",
        "--now",
        "--flat",
        "--ref",
        "--text",
    ];
    let rows = kpi_rows(c, &known)?;
    let e = kpi::Effect {
        reference: need(c, "--ref")?.into(),
        at: whole(c, "--at")?,
        compare: whole(c, "--compare")?,
        days: whole(c, "--days")?,
        now: whole(c, "--now")?,
        flat: (need(c, "--flat")?.parse::<f64>())
            .map_err(|_| format!("{}: --flat is a number", c.op))?,
    };
    let r = e.report(&rows);
    let text = match c.flag("--text") {
        Some(_) => kpi::effect_text(&r),
        None => r.to_json() + "\n",
    };
    print(&text)
}

fn kpi_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "kpi-json" => kpi_json(c),
        "kpi-table" => {
            flags_only(c, &["--days"])?;
            let days = whole::<i64>(c, "--days")?;
            print(&kpi::table(&stdin_value()?, days))
        }
        "kpi-trend" => {
            let rows = kpi_rows(c, &["--at", "--days"])?;
            let (t, days) = (whole(c, "--at")?, whole(c, "--days")?);
            let out: String = (kpi::trend(&rows, t, days).iter())
                .map(|r| r.to_json() + "\n")
                .collect();
            print(&out)
        }
        "kpi-effect" => kpi_effect(c),
        op => Err(Fail::Usage(format!("no op {op}"))),
    }
}

/// A finite number of at least 0, as `--argjson` took it (it refused nan and inf).
fn number(c: &Call, flag: &str) -> Result<f64, String> {
    need(c, flag)?
        .parse()
        .ok()
        .filter(|x: &f64| x.is_finite() && *x >= 0.0)
        .ok_or_else(|| format!("{}: {flag} is a number of at least 0", c.op))
}

/// Every JSON value of the file a flag names, in order.
fn values_flag(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// `v` as compact JSON, or as its text with --text.
fn render(c: &Call, v: &json::Value, text: fn(&json::Value) -> String) -> Result<(), Fail> {
    print(&match c.flag("--text") {
        Some(_) => text(v),
        None => v.to_json() + "\n",
    })
}

/// flow: what came in and went out between --from and --to over the samples in --rows.
fn flow_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--from", "--to", "--hourly", "--text"])?;
    let (a, b) = (whole::<i64>(c, "--from")?, whole::<i64>(c, "--to")?);
    let rows = values_flag(c, "--rows")?;
    let mut f = flow::flow(&flow::Log::new(&rows), a as f64, b as f64);
    if c.flag("--hourly").is_none() {
        f.retain(|(k, _)| k != "hourly");
    }
    render(c, &json::Value::Obj(f), flow::flow_text)
}

/// vs: the --baseline forecast against the samples in --rows at --now.
fn vs_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--baseline", "--now", "--text"])?;
    let t = whole::<i64>(c, "--now")?;
    let b = json_flag(c, "--baseline")?;
    let rows = values_flag(c, "--rows")?;
    let v = flow::vs(&flow::Log::new(&rows), &b, t as f64).map_err(Fail::Read)?;
    render(c, &v, flow::vs_text)
}

/// forecast-scores: one line per baseline in --todo that resolves at --now.
fn scores_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--todo", "--now", "--horizon"])?;
    let (t, hz) = (whole::<i64>(c, "--now")?, number(c, "--horizon")?);
    let todo = values_flag(c, "--todo")?;
    let rows = values_flag(c, "--rows")?;
    let log = flow::Log::new(&rows);
    let mut out = String::new();
    for b in &todo {
        if let Some(s) = flow::forecast_score(&log, b, t as f64, hz).map_err(Fail::Read)? {
            out += &(s.to_json() + "\n");
        }
    }
    print(&out)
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
    let (live, holds) = (lines_flag(c, "--live")?, values_flag(c, "--holds")?);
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
            flags_only(c, &["--days"])?;
            // printed only, as the jq's --arg was: cmd_reds checked it is a whole number
            reds::table(&stdin_values()?, need(c, "--days")?)
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    };
    print(&text.map_err(Fail::Read)?)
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
            let (streak, runs) = (json_flag(c, "--streak")?, json_flag(c, "--runs")?);
            holds::near_streak(&stdin_values()?, &streak, &runs, repo, h).map(|vs| lines_of(&vs))
        }
        "hold-streak-hits" => {
            flags_only(c, &["--streak"])?;
            let streak = json_flag(c, "--streak")?;
            holds::since_green(&stdin_values()?, &streak).map(|vs| lines_of(&vs))
        }
        "hold-streak-record" => {
            flags_only(c, &["--streak", "--failed"])?;
            let failed = need(c, "--failed")?;
            let streak = json_flag(c, "--streak")?;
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
            return print_bytes(&if op == "triage-log-rows" {
                logs.rows(recur)
            } else {
                logs.recent(recur)
            });
        }
        "triage-unit-rows" => {
            flags_only(c, &["--gone"])?;
            let gone = lines_flag(c, "--gone")?;
            triage::unit_rows(&stdin_text()?, &gone.iter().map(String::as_str).collect())
        }
        "triage-unit-gone" => {
            flags_only(c, &[])?;
            triage::units_gone(&stdin_text()?)
        }
        "triage-red-rows" => {
            flags_only(c, &["--watch-state", "--conf-dir"])?;
            let (state, confs) = (need(c, "--watch-state")?, need(c, "--conf-dir")?);
            triage::red_rows(&stdin_text()?, Path::new(state), Path::new(confs))
        }
        "triage-watch-since" => {
            flags_only(c, &["--watch-state", "--watch"])?;
            let (state, w) = (need(c, "--watch-state")?, need(c, "--watch")?);
            let since = triage::watch_since(Path::new(state), w).map_err(Fail::Read)?;
            since.map_or(String::new(), |s| s + "\n")
        }
        op if op.starts_with("triage-watch-") => return watch_reds_op(c),
        "triage-log-lines" => {
            flags_only(c, &["--state-dir", "--since", "--err-re"])?;
            let (sd, since, re) = (
                need(c, "--state-dir")?,
                whole(c, "--since")?,
                need(c, "--err-re")?,
            );
            return print_bytes(&triage::log_lines(Path::new(sd), since, re).map_err(Fail::Read)?);
        }
        "triage-routed" => {
            flags_only(c, &["--routes", "--unrouted"])?;
            let path = match c.flag("--routes") {
                Some(p) => p.to_string(),
                None => routes::setting("TRIAGE_ROUTES", &routes::process_env)?,
            };
            routes::routed(
                &routes::table_of(&path),
                &stdin_text()?,
                c.flag("--unrouted"),
            )
        }
        "triage-settings" => {
            flags_only(c, &[])?;
            routes::settings_sh()
        }
        _ => return routes_op(c),
    };
    print(&text)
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
        _ => routes_op(c),
    }
}

/// The red routes ops (routes.rs).
fn routes_op(c: &Call) -> Result<(), Fail> {
    match c.op.as_str() {
        "watch-row" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&line(&ctx.watch_row(&w[0])))?;
        }
        "watch-fault" => {
            let (ctx, w) = routes_ctx(c, Some(1), &[])?;
            print(&ctx.watch_fault(&w[0]))?;
        }
        "watch-title" => {
            let (ctx, w) = routes_ctx(c, Some(2), &[])?;
            print(&line(&ctx.watch_title(&w[0], &w[1])))?;
        }
        "watch-key" => {
            if c.words.len() != 1 || !c.flags.is_empty() {
                return Err(Fail::Usage("watch-key takes one title".into()));
            }
            print(&format!("{}\n", routes::watch_key(&c.words[0])))?;
        }
        "triage-route" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &[])?;
            let rows = stdin_text()?;
            print(&ctx.triage_route(&rows))?;
        }
        "triage-lookup" => {
            let (mut ctx, keys) = routes_ctx(c, None, &[])?;
            print(&ctx.triage_lookup(keys))?;
        }
        "triage-coverage" => {
            let (mut ctx, _) = routes_ctx(c, Some(0), &["--agents"])?;
            print(&ctx.triage_coverage(need(c, "--agents")?))?;
        }
        "triage-owned-closed" => {
            flags_only(c, &["--pairs"])?;
            let pairs = need(c, "--pairs")?;
            print(&routes::owned_closed(pairs, &stdin_text()?))?;
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &["--text", "--hourly"])
        .map_err(Fail::Usage)
        .and_then(|c| dispatch(&c))
    {
        Ok(()) => 0,
        Err(Fail::Usage(e)) => {
            eprintln!("fleet-bench: store: {e}");
            EX_USAGE
        }
        Err(Fail::Read(e)) => {
            eprintln!("fleet-bench: store: {e}");
            1
        }
        Err(Fail::No) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_call_the_op_does_not_know_is_a_usage_error() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(run_args(&["outcomes-newest"]), EX_USAGE, "needs --dir");
        assert_eq!(run_args(&["outcomes-newest", "--dir"]), EX_USAGE);
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", "/d", "--keep", "."]),
            EX_USAGE
        );
        assert_eq!(run_args(&["outcomes-newest", "x", "--dir", "/d"]), EX_USAGE);
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--now", "1"]),
            EX_USAGE,
            "needs --oldest"
        );
        assert_eq!(
            run_args(&["board-json", "--cache", "/d", "--oldest", "x", "--now", "1"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&["board-tree", "--feed", "/f", "--items", "/i"]),
            EX_USAGE,
            "needs --now"
        );
        assert_eq!(run_args(&["board-vs"]), EX_USAGE);
        assert_eq!(run_args(&["kpi-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["kpi-trend", "--at", "1", "--days", "2"]),
            EX_USAGE,
            "needs the rows"
        );
        assert_eq!(run_args(&["kpi-table"]), EX_USAGE, "needs --days");
        assert_eq!(run_args(&["reds-titles", "x"]), EX_USAGE);
        assert_eq!(run_args(&["watch-key"]), EX_USAGE, "needs a title");
        assert_eq!(run_args(&["watch-key", "a", "--x", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["watch-row", "w"]),
            EX_USAGE,
            "needs the settings"
        );
        assert_eq!(
            run_args(&["triage-owned-closed"]),
            EX_USAGE,
            "needs --pairs"
        );
        let mut all: Vec<&str> = vec!["watch-row"];
        for f in ROUTE_FLAGS {
            all.extend([f, "1"]);
        }
        assert_eq!(run_args(&all), EX_USAGE, "watch-row takes one word");
        all.push("w");
        assert_eq!(run_args(&all), 0, "a watch with no manifest has no row");
        all.extend(["--agents", "/d"]);
        assert_eq!(run_args(&all), EX_USAGE, "watch-row has no --agents");
    }

    #[test]
    fn a_hold_op_checks_its_flags_before_it_reads_stdin() {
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

    /// A scratch dir with an empty file and a file that is not JSON, and their paths.
    fn kpi_scratch(name: &str) -> (Scratch, String, String) {
        let s = Scratch::new(name);
        write(&s.0.join("empty"), "");
        write(&s.0.join("bad"), "{");
        let path = |f: &str| s.0.join(f).display().to_string();
        let (e, b) = (path("empty"), path("bad"));
        (s, e, b)
    }

    /// A kpi op over `outcomes` and empty CI, canary and token rows, plus `more`.
    fn kpi_call(op: &str, outcomes: &str, empty: &str, more: &[&str]) -> i32 {
        let rows = ["--ci", empty, "--canary", empty, "--tokens", empty];
        let mut a = vec![op, "--outcomes", outcomes];
        a.extend_from_slice(&rows);
        a.extend_from_slice(more);
        run_args(&a)
    }

    #[test]
    fn kpi_trend_and_effect_read_their_rows_and_refuse_a_flag_they_do_not_know() {
        let (_s, e, b) = kpi_scratch("bench-cli-kpi-trend");
        let call = |op: &str, o: &str, more: &[&str]| kpi_call(op, o, &e, more);
        let window = ["--at", "1765000000", "--days", "2"];
        assert_eq!(call("kpi-trend", &e, &window), 0);
        assert_eq!(call("kpi-trend", &b, &window), 1, "not JSON");
        let extra = ["--at", "1", "--days", "2", "--live", "{}"];
        assert_eq!(call("kpi-trend", &e, &extra), EX_USAGE);
        let mut more = vec!["--at", "1765000000", "--compare", "1763790400"];
        more.extend(["--days", "14", "--now", "1765000000", "--flat", "0.1"]);
        more.extend(["--ref", "x", "--text"]);
        assert_eq!(call("kpi-effect", &e, &more), 0);
        more[9] = "lots";
        assert_eq!(
            call("kpi-effect", &e, &more),
            EX_USAGE,
            "--flat is a number"
        );
    }

    #[test]
    fn kpi_json_needs_its_key_lists_and_reads_its_inputs_as_json_files() {
        let (s, e, b) = kpi_scratch("bench-cli-kpi-json");
        write(&s.0.join("obj"), "{\"a_max\":1}\n");
        let obj = s.0.join("obj").display().to_string();
        let keys = [
            "--live-keys",
            "a",
            "--owner-keys",
            "b",
            "--counted-keys",
            "c",
        ];
        let mut grade = vec!["--at", "1765000000", "--counts", &e];
        grade.extend(["--limits", &obj, "--live", &e]);
        let full = [&grade[..], &keys].concat();
        assert_eq!(kpi_call("kpi-json", &e, &e, &full), 0);
        assert_eq!(
            kpi_call("kpi-json", &e, &e, &grade),
            EX_USAGE,
            "needs the key lists"
        );
        grade[5] = &b;
        let full = [&grade[..], &keys].concat();
        assert_eq!(
            kpi_call("kpi-json", &e, &e, &full),
            1,
            "--limits is not JSON"
        );
    }

    #[test]
    fn the_flow_ops_need_their_flags_and_fail_on_rows_or_a_baseline_they_cannot_read() {
        let (s, empty, bad) = kpi_scratch("bench-cli-flow");
        write(&s.0.join("base"), r#"{"made_epoch":1,"schedule":[]}"#);
        let base = s.0.join("base").display().to_string();
        let flow = |rows: &str, more: &[&str]| {
            let mut a = vec!["flow", "--rows", rows, "--from", "1", "--to", "2"];
            a.extend_from_slice(more);
            run_args(&a)
        };
        assert_eq!(flow(&empty, &[]), 0);
        assert_eq!(flow(&empty, &["--hourly", "--text"]), 0);
        assert_eq!(flow(&bad, &[]), 1, "rows that are not JSON");
        assert_eq!(flow(&empty, &["--keep", "x"]), EX_USAGE);
        assert_eq!(
            run_args(&["flow", "--rows", &empty, "--to", "2"]),
            EX_USAGE,
            "needs --from"
        );
        assert_eq!(
            run_args(&["vs", "--rows", &empty, "--now", "2"]),
            EX_USAGE,
            "needs --baseline"
        );
        assert_eq!(
            run_args(&[
                "vs",
                "--rows",
                &empty,
                "--baseline",
                &base,
                "--now",
                "2",
                "--text"
            ]),
            0
        );
        assert_eq!(
            run_args(&["vs", "--rows", &empty, "--baseline", &empty, "--now", "2"]),
            1,
            "a null baseline has no made_epoch"
        );
        let scores = |hz: &str| {
            run_args(&[
                "forecast-scores",
                "--rows",
                &empty,
                "--todo",
                &base,
                "--now",
                "2",
                "--horizon",
                hz,
            ])
        };
        assert_eq!(scores("0.5"), 0);
        assert_eq!(scores("x"), EX_USAGE);
        for bad in ["nan", "inf", "-1"] {
            assert_eq!(scores(bad), EX_USAGE, "a horizon of {bad}");
        }
    }

    #[test]
    fn an_empty_store_prints_nothing_and_a_bad_one_exits_1() {
        assert_eq!(run_args(&["outcomes-newest", "--dir", "/no/such/dir"]), 0);
        let s = Scratch::new("bench-cli");
        write(&s.0.join("p/1.jsonl"), "{\"session_id\":\n");
        let d = s.0.display().to_string();
        assert_eq!(run_args(&["outcomes-newest", "--dir", &d]), 1);
        write(&s.0.join("p/1.jsonl"), "{}\n");
        let rows = s.0.join("rows").display().to_string();
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            1,
            "no rows file"
        );
        write(&s.0.join("rows"), "");
        assert_eq!(
            run_args(&["outcomes-newest", "--dir", &d, "--rows", &rows]),
            0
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
        assert_eq!(
            run_args(&["triage-log-lines", "--state-dir", &d, "--since", "0"]),
            EX_USAGE
        );
        assert_eq!(
            run_args(&[
                "triage-log-lines",
                "--state-dir",
                &d,
                "--since",
                "0",
                "--err-re",
                "x"
            ]),
            1
        );
    }
}
