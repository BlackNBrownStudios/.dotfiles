//! Ops that each replace the jq of one fleet-bench bash function whose reads stay bash: kpi-past
//! and waits. The logic lives in its domain module; an arm here reads the flags and stdin and
//! prints.

use super::{flags_only, need, print, stdin_value, values_of, whole, Call, Fail};
use crate::bench::kpi;
use crate::bench::waits;
use fleet_base::json::Value;

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "kpi-past" => {
            flags_only(c, &[])?;
            let past = kpi::past(&stdin_value()?).map_err(Fail::Read)?;
            print(&past)?;
            if !past.is_empty() {
                return Err(Fail::No);
            }
        }
        "waits" => waits_op(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// waits: the job archive's runs and the run ledger (each its first value, none read as []).
fn waits_op(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &["--to", "--job", "--repo", "--jobs", "--runs", "--json"],
    )?;
    let first = |f| -> Result<Value, Fail> {
        Ok(values_of(c, f)?
            .into_iter()
            .next()
            .unwrap_or(Value::Arr(Vec::new())))
    };
    let (jobs, runs) = (first("--jobs")?, first("--runs")?);
    let d = waits::waits(
        &jobs,
        &runs,
        whole(c, "--to")?,
        need(c, "--job")?,
        need(c, "--repo")?,
    );
    match c.flag("--json") {
        Some(_) => print(&(d.to_json() + "\n")),
        None => print(&waits::waits_text(&d)),
    }
}
