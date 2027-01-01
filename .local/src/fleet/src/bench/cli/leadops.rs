//! The lead time over the done items and the release graph.
//!
//! The lead-time ops read what `lead_time_json` gathered: `--items` (the done items, JSON lines)
//! and `--graph` (`hub releases --json`).
//!
//! - `lead-queries --items FILE --graph FILE`: one `<project> <sha>...` line for each project with a
//!   release row and a human item, the arguments of its `release-state released` call.
//! - `lead-time-json --now EPOCH --days N --items FILE --graph FILE [--released-dir DIR]`: the
//!   compact `{hours, p50, at_merge, in_release, unreleased, unknown}`; DIR holds each
//!   project's `release-state released` output, one file a project.

use super::{flags_only, print, whole, Fail};
use crate::bench::lead;
use fleet_base::call::Call;
use std::path::Path;

/// Runs a lead-time op; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "lead-queries" | "lead-time-json" => lead_cmd(c)?,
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
    let items = super::values_of(c, "--items")?;
    let graph = super::values_of(c, "--graph")?;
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
