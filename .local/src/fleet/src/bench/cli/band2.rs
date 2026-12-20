//! Plan P148's ops: the jq and awk of one depth-2 or depth-3 fleet-bench function each (chain,
//! core, findings, reds, review, scorecard), whose reads stay bash. The logic lives in its domain
//! module; an arm reads the flags and stdin and prints. A jq that ran once per input value runs
//! once per value on stdin here, so empty stdin prints nothing, as jq did. An op it does not know
//! goes on to band4 (P150), as the dispatch line has no room for one more.

use super::{
    first_at, flags_only, json_flag, need, print, print_lines, stdin_values, text_of, values_of,
    whole, Call, Fail,
};
use crate::bench::scorecard::stats;
use crate::bench::{chain_local, findings_text, merges, outcomes, prom, prs_view, reds};
use crate::json::Value;

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "chain-board" => each_text(c, &[], chain_local::board_kv)?,
        "merge-paths" => merge_paths(c)?,
        "outcomes-latest" => {
            flags_only(c, &[])?;
            let rows = stdin_values()?
                .iter()
                .map(outcomes::latest)
                .collect::<Result<Vec<_>, _>>();
            print_lines(&rows.map_err(Fail::Read)?)?;
        }
        "health-text" => {
            flags_only(c, &[])?;
            let (out, down) = findings_text::health_text(&text_of(None)?);
            print(&out)?;
            if down {
                return Err(Fail::No);
            }
        }
        "red-cleanup-items" => {
            flags_only(c, &[])?;
            let items = reds::red_cleanup(stdin_values()?).map_err(Fail::Read)?;
            print(&(Value::Arr(items).to_json() + "\n"))?;
        }
        "forgejo-prs" => {
            flags_only(c, &["--repo"])?;
            let repo = need(c, "--repo")?;
            for v in stdin_values()? {
                print_lines(&prs_view::forgejo_rows(repo, &v).map_err(Fail::Read)?)?;
            }
        }
        "prs-check" => {
            let class = need(c, "--class")?.to_string();
            each_text(c, &["--class"], |j| prs_view::check_text(j, &class))?;
        }
        "prs-text" => each_text(c, &[], prs_view::summary_text)?,
        "prom-rows" => {
            let waiting = c.flag("--waiting").is_some();
            each_text(c, &["--waiting"], |v| prom::result_rows(v, waiting))?;
        }
        "prom-window" => {
            flags_only(c, &["--now", "--old", "--file"])?;
            let (t, old) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--old")?);
            let text = text_of(Some(need(c, "--file")?))?;
            print(&prom::tsv_window(&text, t as f64, old as f64))?;
        }
        "loop-text" => loop_text(c)?,
        "bench-stats" => {
            flags_only(c, &["--stats", "--ci"])?;
            let (w, ci) = (values_of(c, "--stats")?, values_of(c, "--ci")?);
            print_lines(&stats::bench_stats(&w, ci).map_err(Fail::Read)?)?;
        }
        _ => return super::band4::op(c),
    }
    Ok(true)
}

/// A text view run on each JSON value on stdin, as `jq -r` runs its filter on each input.
pub(super) fn each_text(
    c: &Call,
    flags: &[&str],
    f: impl Fn(&Value) -> Result<String, String>,
) -> Result<(), Fail> {
    flags_only(c, flags)?;
    for v in stdin_values()? {
        print(&f(&v).map_err(Fail::Read)?)?;
    }
    Ok(())
}

/// merge-paths: each project the progress rows on stdin sampled since --since, and its checkout.
fn merge_paths(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--since", "--map", "--idx"])?;
    let since = whole::<i64>(c, "--since")?;
    let (map, idx) = (first_at(c, "--map")?, json_flag(c, "--idx")?);
    print(&merges::merge_paths(since, &map, &idx, &stdin_values()?).map_err(Fail::Read)?)
}

/// loop-text: cmd_loop's summary and rows, or with --firing its briefing sentences, of the
/// episodes on stdin; nothing for none.
fn loop_text(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--firing"])?;
    let t = whole::<i64>(c, "--now")?;
    let rows = stdin_values()?;
    if rows.is_empty() {
        return Ok(());
    }
    let out = if c.flag("--firing").is_some() {
        findings_text::loop_firing(t, &rows)
    } else {
        findings_text::loop_text(&rows)
    };
    print(&out.map_err(Fail::Read)?)
}
