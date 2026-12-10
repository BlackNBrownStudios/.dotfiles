//! The reds and asks store ops (`fleet-bench store reds-*`, `asks-*`): the flags of reds.sh's and
//! ledger.sh's calls read into reds.rs and ledger.rs, and their text printed.
//!
//! The reds ops (reds.sh's math over what it gathered):
//!
//! - `reds-json --live FILE --watches FILE --holds FILE --parsed FILE --alerted FILE
//!   --quarantined FILE --now EPOCH --hold-s SECONDS --samples N`: reds_json's rows, one compact
//!   row a line, from the queue items' array on stdin; `--live` is a file of keys, one a line, the
//!   rest each a JSON value in its file.
//! - `reds-counts --fix EPOCH --partial RC` and `reds-table --days N --backs B`: those rows, read
//!   on stdin, as the reds KPI lines (`?` for reds_unfixed when RC is not 0) and as cmd_reds' text
//!   (naming each red queued again after B or more closes).
//!
//! The asks ops read ask_rows' array on stdin:
//!
//! - `asks-page --last TEXT`: the digest page, the sessions sampled at TEXT.
//! - `asks-line --top K --max N`: the one plain line, the first K asks that fit in N codepoints.
//! - `asks-counts --stale-days D`: the ledger's asks_pending and asks_stale lines.

use super::cli::{
    first_at, flags_only, need, number, print, stdin_value, stdin_values, whole, Fail,
};
use super::{ledger, reds};
use crate::call::Call;

/// Runs a reds-* or asks-* op; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        op if op.starts_with("reds-") => reds_op(c)?,
        op if op.starts_with("asks-") => asks_op(c)?,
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
    const FILES: [&str; 6] = [
        "--live",
        "--watches",
        "--holds",
        "--parsed",
        "--alerted",
        "--quarantined",
    ];
    flags_only(
        c,
        &[&FILES[..], &["--now", "--hold-s", "--samples"]].concat(),
    )?;
    let (now, hold_s, samples) = (
        whole::<i64>(c, "--now")?,
        number(c, "--hold-s")?,
        number(c, "--samples")?,
    );
    let f = reds::Facts {
        live: lines_flag(c, "--live")?,
        watches: first_at(c, "--watches")?,
        holds: first_at(c, "--holds")?,
        parsed: first_at(c, "--parsed")?,
        alerted: first_at(c, "--alerted")?,
        quarantined: first_at(c, "--quarantined")?,
        now: now as f64,
        hold_s,
        samples,
    };
    let rows = reds::rows(&stdin_value()?, &f).map_err(Fail::Read)?;
    print(&rows.iter().map(|r| r.to_json() + "\n").collect::<String>())
}

fn reds_op(c: &Call) -> Result<(), Fail> {
    let text = match c.op.as_str() {
        "reds-json" => return reds_json(c),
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
