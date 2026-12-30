//! Ops that each replace the jq of one fleet-bench bash function whose reads stay bash: kpi-past,
//! waits, trainee-days and vitals. The logic lives in its domain module; an arm here reads the flags
//! and stdin and prints.

use super::{flags_only, need, print, stdin_value, text_of, values_of, whole, Call, Fail};
use crate::bench::kpi_logs;
use crate::bench::waits;
use crate::bench::{kpi, prom};
use crate::json::Value;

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
        "trainee-days" => {
            flags_only(c, &["--now", "--lanes", "--floor"])?;
            let read = |f| Ok::<_, Fail>(lossy(need(c, f)?).unwrap_or_default());
            let (lanes, floor) = (read("--lanes")?, read("--floor")?);
            let now = whole::<i64>(c, "--now")?;
            print(&kpi_logs::trainee_days(
                now,
                &text_of(None)?,
                &lanes,
                &floor,
            ))?;
        }
        "vitals" => {
            flags_only(c, &["--spec", "--form"])?;
            let rows = prom::vital_rows(need(c, "--spec")?, &stdin_value()?).map_err(Fail::Read)?;
            match c
                .flag("--form")
                .map_or(Ok("json"), |_| form(c, &["json", "table"]))?
            {
                "table" => print(&prom::vitals_table(&rows))?,
                _ => print(&(rows.to_json() + "\n"))?,
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `--form`, one of `forms`.
fn form<'a>(c: &'a Call, forms: &[&str]) -> Result<&'a str, Fail> {
    let f = need(c, "--form")?;
    match forms.contains(&f) {
        true => Ok(f),
        false => Err(Fail::Usage(format!(
            "{}: --form takes {}",
            c.op,
            forms.join(", ")
        ))),
    }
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

/// A file's text, a bad byte read as U+FFFD as jq reads it; none when it cannot be read.
fn lossy(p: &str) -> Option<String> {
    crate::outcomes::read(std::path::Path::new(p)).ok()
}
