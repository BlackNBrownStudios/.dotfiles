//! The tick ops (`super::super::tick`): what moved since the last tick, the rows a blind source
//! keeps, the eta cells, the overdue verdicts and the state document.

use super::super::tick::{self, Doc};
use super::{now, only, put, read_path, stdin_text, whole, words};
use crate::call::Call;
use crate::clock;
use crate::json;

/// A file the op reads, which must be there.
fn read(c: &Call, path: &str) -> Result<String, String> {
    read_path(c, path, path)
}

/// A file a pass writes only when it has a line for it: missing is empty.
fn read_some(c: &Call, path: &str) -> Result<String, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        _ => read(c, path),
    }
}

fn lines(out: Vec<String>) {
    put(&out.into_iter().map(|l| l + "\n").collect::<String>());
}

/// A flag's JSON number (an `--argjson` of jq's).
fn number(c: &Call, name: &str) -> Result<json::Value, String> {
    let v = super::need(c, name)?;
    json::number(v).ok_or(format!("{}: {name} {v:?} is not a number", c.op))
}

fn state_doc(c: &Call) -> Result<(), String> {
    only(
        c,
        &[
            "--now",
            "--host",
            "--order",
            "--finished",
            "--progress",
            "--idle-min",
        ],
    )?;
    let [unread, silent, asks, rows, stopped, eta, od] = words::<7>(c)?;
    let (unread, silent) = (read_some(c, unread)?, read_some(c, silent)?);
    let (asks, rows, stopped) = (read(c, asks)?, read(c, rows)?, read(c, stopped)?);
    let (eta, od) = (read(c, eta)?, read(c, od)?);
    let need = |name| super::need(c, name);
    let d = Doc {
        now: whole(c, "--now")?,
        host: need("--host")?,
        order: need("--order")?,
        finished: need("--finished")?,
        progress: need("--progress")?,
        idle_min: need("--idle-min")?,
        unreadable: &unread,
        silent: &silent,
        asks: &asks,
        rows: &rows,
        stopped: &stopped,
        eta: &eta,
        overdue: &od,
    };
    put(&(tick::state_doc(&d)
        .map_err(|e| format!("{}: {e}", c.op))?
        .to_pretty()
        + "\n"));
    Ok(())
}

/// The tick ops: transitions, keep-blind, eta-cells, overdue, state-doc.
pub(super) fn op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "transitions" => {
            only(c, &[])?;
            let [prev, cur] = words::<2>(c)?;
            lines(tick::transitions(&read(c, prev)?, &read(c, cur)?));
        }
        "keep-blind" => {
            only(c, &[])?;
            let [prev, cur, blind] = words::<3>(c)?;
            let (prev, cur, blind) = (read(c, prev)?, read(c, cur)?, read(c, blind)?);
            lines(tick::keep_blind(&prev, &cur, &blind));
        }
        "eta-cells" => {
            only(c, &[])?;
            words::<0>(c)?;
            lines(tick::eta_cells(&stdin_text(c)?, &clock::local_day(now())));
        }
        "overdue" => {
            only(c, &["--now", "--floor"])?;
            let [rows, eta] = words::<2>(c)?;
            let (now, floor) = (number(c, "--now")?, number(c, "--floor")?);
            let (rows, eta) = (read(c, rows)?, read(c, eta)?);
            let v = tick::overdue(now.f(), &floor, &rows, &eta)
                .map_err(|e| format!("{}: {e}", c.op))?;
            put(&(v.to_json() + "\n"));
        }
        "state-doc" => state_doc(c)?,
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}
