//! The lead time over the done items and the release graph, and the oldest open request on the board.
//!
//! The lead-time ops read what `lead_time_json` gathered: `--items` (the done items, JSON lines)
//! and `--graph` (`hub releases --json`).
//!
//! - `lead-queries --items FILE --graph FILE`: one `<project> <sha>...` line for each project with a
//!   release row and a human item, the arguments of its `release-state released` call.
//! - `lead-time-json --now EPOCH --days N --items FILE --graph FILE [--released-dir DIR]`: the
//!   compact `{hours, p50, at_merge, in_release, unreleased, unknown}`; DIR holds each
//!   project's `release-state released` output, one file a project.
//! - `oldest-requested --now EPOCH`: the board feed on stdin, its oldest open `#requested` agent
//!   row as compact `{project, id, since, h}`; nothing when there is none.

use super::{flags_only, need, print, stdin_values, whole, Fail};
use crate::bench::{board, lead, oldest_request};
use fleet_base::call::Call;
use fleet_base::json;
use std::path::Path;

/// Runs a lead-time op or oldest-requested; false for an op that is neither.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "lead-queries" | "lead-time-json" => lead_cmd(c)?,
        "oldest-requested" => oldest_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The lead-time ops: the queries `release-state` is asked, the lead time.
fn lead_cmd(c: &Call) -> Result<(), Fail> {
    let known = ["--items", "--graph", "--now", "--days", "--released-dir"];
    flags_only(
        c,
        if c.op == "lead-queries" {
            &known[..2]
        } else {
            &known
        },
    )?;
    let items = values_flag(c, "--items")?;
    let graph = values_flag(c, "--graph")?;
    if c.op == "lead-queries" {
        let lines = lead::queries(&items, &graph).map_err(Fail::Read)?;
        return print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>());
    }
    let w = lead::Window {
        t: whole(c, "--now")?,
        days: whole(c, "--days")?,
    };
    let recs = match c.flag("--released-dir") {
        Some(d) => lead::released(Path::new(d)).map_err(Fail::Read)?,
        None => Vec::new(),
    };
    let v = lead::lead_time(&items, &graph, &recs, &w).map_err(Fail::Read)?;
    print(&(v.to_json() + "\n"))
}

/// oldest-requested: the oldest open request of each board feed on stdin.
fn oldest_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now"])?;
    let t = whole::<i64>(c, "--now")?;
    let rows = oldest_request::oldest(&stdin_values()?, t).map_err(Fail::Read)?;
    print(&rows.iter().map(|r| r.to_json() + "\n").collect::<String>())
}

/// The JSON values of the file a flag names.
fn values_flag(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}
