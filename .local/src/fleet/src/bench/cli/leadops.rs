//! The ops chain.sh asks for (the lead time and wants side of the chain): the lead time over the done items and the release graph, the trust
//! gate on its KPIs, the wants the ingest record counts and the oldest open request on the board.
//!
//! The lead-time ops read what `lead_time_json` gathered: `--items` (the done items, JSON lines)
//! and `--graph` (`hub releases --json`).
//!
//! - `lead-queries --items FILE --graph FILE`: one `<project> <sha>...` line for each project with a
//!   release row and a human item, the arguments of its `release-state released` call.
//! - `lead-time-json --now EPOCH --days N --items FILE --graph FILE [--released-dir DIR]`: the
//!   compact `{hours, p50, at_merge, in_release, unreleased, unknown}`; DIR holds each
//!   project's `release-state released` output, one file a project.
//! - `lead-untrusted --kv FILE --bars FILE --trust WORDS`: a line for each KPI in WORDS the
//!   `key=value` lines in `--kv` leave unread, without a `_min` in `--bars`, or under it.
//! - `wants-stats --ingest FILE --now EPOCH --days N --fix-since EPOCH`: the ingest record's
//!   `{total, unstamped, by_project}`, compact.
//! - `oldest-requested --now EPOCH`: the board feed on stdin, its oldest open `#requested` agent
//!   row as compact `{project, id, since, h}`; nothing when there is none.

use super::{flags_only, need, print, whole, Fail};
use crate::bench::{board, lead, wants};
use crate::call::Call;
use crate::json;
use std::io::Read;
use std::path::Path;

/// Runs a lead-time or wants op; false for an op that is neither.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "lead-queries" | "lead-time-json" | "lead-untrusted" => lead_cmd(c)?,
        "wants-stats" | "oldest-requested" => wants_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The text of the file a flag names, as jq read a file (invalid UTF-8 replaced).
fn lossy_text(c: &Call, flag: &str) -> Result<String, Fail> {
    let f = need(c, flag)?;
    let bytes = std::fs::read(f).map_err(|e| Fail::Read(format!("{f}: {e}")))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The lead-time ops: the queries `release-state` is asked, the lead time, the trust gate.
fn lead_cmd(c: &Call) -> Result<(), Fail> {
    if c.op == "lead-untrusted" {
        flags_only(c, &["--kv", "--bars", "--trust"])?;
        let lines = lead::untrusted(
            &lossy_text(c, "--kv")?,
            &lossy_text(c, "--bars")?,
            need(c, "--trust")?,
        );
        return print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>());
    }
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

/// The wants ops: the ingest record's unstamped count, the oldest open request on the board.
fn wants_cmd(c: &Call) -> Result<(), Fail> {
    if c.op == "oldest-requested" {
        flags_only(c, &["--now"])?;
        let t = whole::<i64>(c, "--now")?;
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| Fail::Read(format!("stdin: {e}")))?;
        let text = String::from_utf8_lossy(&bytes);
        let feeds: Vec<json::Value> = json::stream(&text)
            .map(|r| {
                r.map(|(v, _)| v)
                    .map_err(|_| Fail::Read("stdin is not JSON".into()))
            })
            .collect::<Result<_, _>>()?;
        let rows = wants::oldest(&feeds, t).map_err(Fail::Read)?;
        return print(&rows.iter().map(|r| r.to_json() + "\n").collect::<String>());
    }
    flags_only(c, &["--ingest", "--now", "--days", "--fix-since"])?;
    let w = wants::Window {
        t: whole(c, "--now")?,
        days: whole(c, "--days")?,
        fix: whole(c, "--fix-since")?,
    };
    let v = wants::stats(&lossy_text(c, "--ingest")?, &w).map_err(Fail::Read)?;
    print(&(v.to_json() + "\n"))
}

/// The JSON values of the file a flag names.
fn values_flag(c: &Call, flag: &str) -> Result<Vec<json::Value>, Fail> {
    board::values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}
