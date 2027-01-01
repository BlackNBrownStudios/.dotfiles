//! Two ops over gathered inputs: `prio-defaults` (the priority defaults the chain record shows) and
//! `local-figures` (chain's machine-local lines). The logic lives in its domain module; an arm here
//! reads the flags and stdin and prints.

use super::{flags_only, need, print, stdin_values, whole, Call, Fail};
use crate::bench::chain_local::{self as chain, Local};
use crate::bench::prio;
use fleet_base::json::Value;

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "prio-defaults" => prio_defaults(c)?,
        "local-figures" => local_figures(c)?,
        _ => return Ok(false),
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

/// A file's text, a bad byte read as U+FFFD as jq reads it; none when it cannot be read.
fn lossy(p: &str) -> Option<String> {
    crate::outcomes::read(std::path::Path::new(p)).ok()
}
