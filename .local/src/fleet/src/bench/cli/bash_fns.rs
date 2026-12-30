//! Ops that each replace one fleet-bench bash function whole, its body now one call to the op
//! (the call graph's band 0, plan P144), or the jq of one in band 1 whose reads stay bash (plan
//! P145: waits, trainee-days, vitals; plan P146, `band1`: the jq, awk and sed of
//! chain, core, findings and scorecard; plan P147, `band2`: those of kpi, forecast and sample at
//! depth 2 and 3). The logic lives in its domain module; an arm here reads the flags and stdin and
//! prints.

use super::{
    flags_only, need, print, print_lines, stdin_value, stdin_values, text_of, values_of, whole,
    Call, Fail,
};
use crate::bench::chain_local::{self as chain, Local};
use crate::bench::kpi_logs;
use crate::bench::waits;
use crate::bench::{kpi, prio, prom, sample, scorecard};
use fleet_base::json::{self, Value};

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
        _ => return band1(c),
    }
    Ok(true)
}

/// prio-defaults: the board feed on stdin against the chain record in `--ingest`, as `--form` json
/// (the counts), text (them for a human) or kv (the chain count's `prio_default=`, `?` when the feed or
/// the record cannot be read). json and text fail when they cannot be read.
fn prio_defaults(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--form", "--ingest", "--gap", "--sample", "--tz"])?;
    let form = c.flag("--form").unwrap_or("json");
    if !matches!(form, "json" | "text" | "kv") {
        return Err(Fail::Usage(format!("--form {form}: json, text or kv")));
    }
    let num = |f: &str| super::real(c, f).map_err(Fail::Usage);
    let (gap, sample, tz) = (num("--gap")?, num("--sample")? as usize, need(c, "--tz")?);
    let ingest = need(c, "--ingest")?;
    let read = || -> Result<Option<Value>, Fail> {
        let log = std::fs::read(ingest).map_err(|e| Fail::Read(format!("{ingest}: {e}")))?;
        let o = prio::origins(&String::from_utf8_lossy(&log), gap).map_err(Fail::Read)?;
        Ok(stdin_values()?
            .iter()
            .find_map(|f| prio::defaults(f, &o, sample, tz)))
    };
    match (form, read()) {
        ("kv", Ok(Some(pd))) => print(&format!("prio_default={}\n", pd.at("total").text())),
        ("kv", _) => print("prio_default=?\n"),
        ("text", Ok(Some(pd))) => print(&chain::prio_text(&pd).map_err(Fail::Read)?),
        (_, Ok(Some(pd))) => print(&(pd.to_json() + "\n")),
        (_, Ok(None)) => Err(Fail::No),
        (_, Err(e)) => Err(e),
    }
}

/// P146's ops, each the jq, awk or sed of one band-1 function whose reads stay bash.
fn band1(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "prio-defaults" => prio_defaults(c)?,
        "local-figures" => local_figures(c)?,
        "claimed" => {
            flags_only(c, &[])?;
            let rows = stdin_values()?;
            print_lines(
                &rows
                    .into_iter()
                    .filter(scorecard::claimed)
                    .collect::<Vec<_>>(),
            )?;
        }
        _ => return band2(c),
    }
    Ok(true)
}

/// P147's ops, each the jq, awk or sed of one band-2 or band-3 function whose reads stay bash.
fn band2(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "sample-rows" => {
            flags_only(c, &["--t", "--holds"])?;
            let holds = json::parse(need(c, "--holds")?)
                .ok_or_else(|| Fail::Usage("sample-rows: --holds is no JSON".into()))?;
            let rows = sample::session_rows(whole(c, "--t")?, &holds, &stdin_values()?);
            print_lines(&rows.map_err(Fail::Read)?)?;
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

/// local-figures: chain_local's lines, from the doctor's last run in --doctor, the dups command
/// --dups-cmd run now (words split on blanks; one that fails reads `?`) and the stock file; a file
/// that cannot be read reads `?`.
fn local_figures(c: &Call) -> Result<(), Fail> {
    let f = [
        "--now",
        "--doctor",
        "--stock",
        "--stock-max-s",
        "--dups-cmd",
    ];
    flags_only(c, &f)?;
    let doctor = lossy(need(c, "--doctor")?);
    let stock = lossy(need(c, "--stock")?);
    let dups = chain::command_text(need(c, "--dups-cmd")?);
    print(&chain::local_figures(&Local {
        t: whole(c, "--now")?,
        doctor: doctor.as_deref(),
        dups: dups.as_deref(),
        stock: stock.as_deref(),
        stock_max_s: whole(c, "--stock-max-s")?,
    }))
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
