//! The `chain-links` and `chain-release` store ops of `fleet-bench store`: the flags and files of
//! `chain.sh`'s read cache, handed to `chain` to count.
//!
//! - `chain-links --now EPOCH --days N --fix EPOCH --grace SECONDS [--items FILE] [--done FILE]
//!   [--feed FILE] [--projects FILE] [--ci FILE] [--reopens FILE] [--orphans FILE] [--epics FILE]
//!   [--canary FILE]`: chain_links' ten `key=value` lines over the reads it gathered; a source with
//!   no flag is one it could not read, so its KPIs print `?`. `--orphans`, `--epics` and `--canary`
//!   are what the jq home of row_owned, epic_landed and run_mode_is answered (chain.sh asks it).
//! - `chain-release`: release_kpis' `{overdue, drift}` on stdin as chain_release's two lines.

use super::cli::{flags_only, print, stdin_value, whole, Fail};
use super::{board, chain};
use crate::call::Call;
use crate::json;
use std::path::Path;

fn print_strs(lines: &[String]) -> Result<(), Fail> {
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// chain-links: the link KPIs over the reads chain_links gathered, one `key=value` line each.
fn links_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--fix",
            "--grace",
            "--items",
            "--done",
            "--feed",
            "--projects",
            "--ci",
            "--reopens",
            "--orphans",
            "--epics",
            "--canary",
        ],
    )?;
    let read = |f: &str| -> Result<Option<json::Value>, Fail> {
        c.flag(f)
            .map(|p| board::first(Path::new(p)).map_err(Fail::Read))
            .transpose()
    };
    let l = chain::Links {
        t: whole(c, "--now")?,
        days: whole(c, "--days")?,
        fix: whole(c, "--fix")?,
        grace: whole(c, "--grace")?,
        items: read("--items")?,
        done: read("--done")?,
        feed: read("--feed")?,
        projects: read("--projects")?,
        ci: read("--ci")?,
        reopens: read("--reopens")?.unwrap_or(json::Value::Obj(vec![])),
        orphans: read("--orphans")?,
        epics: read("--epics")?,
        canary: read("--canary")?
            .iter()
            .flat_map(|v| v.items())
            .filter_map(|v| v.as_f64().map(|n| n as usize))
            .collect(),
    };
    print_strs(&chain::lines(&l).map_err(Fail::Read)?)
}

/// Runs `chain-links` or `chain-release`; false when the op is neither.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "chain-links" => links_cmd(c)?,
        "chain-release" => {
            flags_only(c, &[])?;
            print_strs(&chain::release_lines(&stdin_value()?))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
