//! The reds-spent, triage, watch and asks store ops (`fleet-bench store reds-spent`, `triage-*`,
//! `watch-*`, `asks-*`): the flags of fleet-triage's, sentinel-watch.sh's and ledger.sh's calls read
//! into triage.rs, watch.rs and ledger.rs, and their text printed. Each reads its flags before
//! stdin, so a wrong call fails at once. What is red now and the cleanup holds are native
//! (bench/native/reds).
//!
//! The triage ops (fleet-triage's helpers, triage.rs):
//!
//! - `triage-log-recent --recur N`: of log_lines' lines on stdin, log_recent's keys (`runner <name>`
//!   and each signature its newest N runs logged).
//! - `triage-verdict-at --state-dir DIR --key KEY`: runner_verdict_at, the epoch of the newest reading
//!   runner or fix(logs) row KEY rests on: its runner's last-outcome in DIR, or the finish of the newest
//!   run of log_lines' lines on stdin that logged its signature; nothing for any other row or unread.
//! - `triage-unit-gone`: of failed_units' lines on stdin, `<unit> TAB <Result> TAB <why>` for each
//!   unit with nothing left to fix but its failed state.
//! - `reds-spent --file FILE --stale-min M`: the reds_spent KPI line.
//! - `triage-watch-since --watch-state DIR --watch W`: the epoch W's `.since` holds when its first
//!   line is all digits, else nothing (a missing file too); exits 1 when the file cannot be read.
//! - `triage-routed [--routes FILE] [--unrouted R]`: `<route> TAB <text>` for each text on stdin, one
//!   a line, the first FILE line whose ERE matches routes, else R, else none; no FILE is the
//!   TRIAGE_ROUTES setting.
//! - `triage-settings`: `: "${NAME:=default}"` for each triage setting (routes::SETTINGS), the
//!   defaults fleet-bench evals.
//!
//! The watch reader ops (sentinel-watch.sh's rules, watch.rs); a test exits 0 or 1:
//!
//! - `watch-level MANIFEST STATE_DIR`: the trip's level, no newline; `watch-stale MANIFEST
//!   [LASTRUN [NOW]]`: stale past three intervals; `watch-paused W --watches DIR`.
//! - `watch-uncovered STATE_DIR W --quarantine DIR`: each red line no quarantine cover has;
//!   `watch-quarantined STATE_DIR W [NOW] --quarantine DIR`: an open quarantine covers every red.
//!
//! The asks ops read the `hub needs --json` document on stdin:
//!
//! - `asks-page --last TEXT`: the digest page, the sessions sampled at TEXT.
//! - `asks-line --top K --max N`: the one plain line, the first K asks that fit in N codepoints;
//!   nothing when no ask waits.
//! - `asks-counts --stale-days D`: the ledger's asks_pending and asks_stale lines.

use super::cli::{
    flags_only, known_flags, number, print, stdin_bytes, stdin_value, text_of, whole, Fail,
};
use super::{ledger, routes, triage, watch};
use crate::call::{need, Call};
use std::path::Path;

/// Runs reds-spent, an asks-* op or one of triage.rs's or watch.rs's ops; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        op if op.starts_with("asks-") => asks_op(c)?,
        // by name: the other triage-* and watch-* ops (triage-route, watch-row, ...) are routes.rs's
        "reds-spent" | "triage-log-recent" | "triage-verdict-at" | "triage-unit-gone"
        | "triage-watch-since" | "triage-routed" | "triage-settings" => triage_op(c)?,
        "watch-level" | "watch-stale" | "watch-uncovered" | "watch-quarantined"
        | "watch-paused" => watch_op(c)?,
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

/// A row for each red item with no state on this machine (triage.rs red_rows), each dated from
/// `file` (red_since). `keep` rewrites the file; only a missing file reads empty, and one it could
/// not read is not rewritten: rewriting it would restart every red.
pub fn red_rows(
    items: &str,
    state: &Path,
    confs: &Path,
    file: &str,
    now: i64,
    gap: i64,
    keep: bool,
) -> String {
    let (prior, keep) = match std::fs::read_to_string(file) {
        Ok(t) => (t, keep),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), keep),
        Err(e) => {
            super::routes::say(&format!("red-rows: cannot read {file}: {e}"));
            (String::new(), false)
        }
    };
    let (text, since) = triage::red_since(&prior, items, now, gap);
    if keep {
        if let Err(e) = keep_since(file, &text) {
            // the rows still go out; the next pass dates its reds from then
            super::routes::say(&format!("red-rows: cannot write {file}: {e}"));
        }
    }
    triage::red_rows(items, state, confs, &since)
}

fn triage_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "reds-spent" => {
            flags_only(c, &["--file", "--stale-min"])?;
            let (file, m) = (need(c, "--file")?, whole::<u64>(c, "--stale-min")?);
            triage::reds_spent(Path::new(file), m, std::time::SystemTime::now())
        }
        "triage-log-recent" => {
            flags_only(c, &["--recur"])?;
            let recur = whole::<usize>(c, "--recur")?;
            return print(&triage::logs(&stdin_bytes()?, recur).recent(recur));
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
        "triage-unit-gone" => {
            flags_only(c, &[])?;
            triage::units_gone(&text_of(None)?)
        }
        "triage-watch-since" => {
            flags_only(c, &["--watch-state", "--watch"])?;
            let (state, w) = (need(c, "--watch-state")?, need(c, "--watch")?);
            let since = triage::watch_since(Path::new(state), w).map_err(Fail::Read)?;
            since.map_or(String::new(), |s| s + "\n")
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
        for op in ["triage-route", "triage-lookup", "triage-coverage"] {
            let c = Call::parse(&[op.to_string()], &[]).unwrap();
            assert!(matches!(super::op(&c), Ok(false)), "{op} is routes.rs's");
        }
    }

    #[test]
    fn a_kept_op_checks_its_flags_before_it_reads_stdin() {
        assert_eq!(
            run_args(&["reds-spent", "--file", "/f"]),
            EX_USAGE,
            "needs --stale-min"
        );
        assert_eq!(
            run_args(&["triage-log-recent", "--recur", "2", "--state-dir", "/d"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["triage-watch-since", "--watch", "w"]), EX_USAGE);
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
    }
}
