//! Plan P150's ops: the jq of fleet-bench's depth-4 to depth-6 functions (chain, core, reds,
//! forecast, canary-harvest), whose reads stay bash. The logic lives in its domain module; an arm
//! reads the flags and stdin and prints.
//!
//! - `prom-snapshot`: prom_rows' tab rows on stdin as `{metric: {label: value}}`, pretty.
//! - `hold-keys`, `chain-queue`, `chain-pipeline`, `harvest-view`: a text line or lines of each
//!   value on stdin (a hold record, a wants answer, a pipeline answer, a harvest task);
//!   `chain-queue` prints `wants_unstamped=?` for none, a wants read that failed.
//! - `ownerless [--check]`: the items_owned items on stdin, chain_notes' note or pipeline's check.
//! - `chain-held --chain FILE --bars FILE --trust WORDS`: the lead-trust KPIs the chain JSON
//!   leaves under their bars, joined by ", ".
//! - `chain-json --keys WORDS`: each KPI table on stdin cut to those keys, compact.
//! - `keep --type array|object`: the stdin values of that type, compact; exit 1 for none.
//! - `pipeline-check --kind age|mix|chain-lag [--limits JSON]`: pipeline --check's line over its
//!   read on stdin; exit 1 when the read gives none, as `jq -e` did.
//! - `pipeline-text --mix FILE [--json]`: the pipeline answer on stdin with its mix, as the table
//!   or as compact JSON.
//! - `throughput-text --from E --to E --at AT --snap FILE --merges FILE --queue FILE --runs FILE
//!   --ledger read|missing`: cmd_throughput's report, live when AT is `now`; a missing ledger's
//!   runs are unread.
//! - `harvest-plan --log FILE --week W`: canary_harvest's numbers and lists over the config on
//!   stdin; a log that does not read counts as none.
//! - `harvest-task --id ID --project P --week W --pr FILE --cfg FILE`: harvest_one's task over the
//!   git half on stdin.
//! - `epics-split --dir DIR`: appends each epic score on stdin to `DIR/<project>/epics/scores.jsonl`.

use super::band2::each_text;
use super::{
    first_at, flags_only, json_flag, print, print_lines, stdin_values, text_of, Call, Fail,
};
use crate::bench::pipeline::view;
use crate::bench::throughput_view::{self, Reads};
use crate::bench::{chain_view, forecast, harvest, prom};
use crate::call::need;
use crate::json::{self, Value};
use std::io::Write;

/// Band 2 then band 4, as one dispatch arm. It runs ahead of reds_ops,
/// whose hold- prefix would otherwise take hold-keys.
pub(super) fn ops(c: &Call) -> Result<bool, Fail> {
    Ok(super::band2::op(c)? || op(c)?)
}

/// The ops; false for an op that is not one.
fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "prom-snapshot" => {
            flags_only(c, &[])?;
            let snap = prom::snapshot(&text_of(None)?).map_err(Fail::Read)?;
            print(&(snap.to_pretty() + "\n"))?;
        }
        "hold-keys" => each_text(c, &[], |v| Ok(chain_view::hold_key(v)? + "\n"))?,
        "chain-queue" => {
            flags_only(c, &[])?;
            let wants = stdin_values()?;
            if wants.is_empty() {
                print("wants_unstamped=?\n")?;
            }
            print(
                &wants
                    .iter()
                    .map(|v| chain_view::queue_kv(v) + "\n")
                    .collect::<String>(),
            )?;
        }
        "chain-pipeline" => each_text(c, &[], |v| Ok(chain_view::pipeline_kv(v)))?,
        "harvest-view" => each_text(c, &[], |v| Ok(harvest::dry(v)? + "\n"))?,
        "ownerless" => ownerless(c)?,
        "chain-held" => chain_held(c)?,
        "chain-json" => chain_json(c)?,
        "keep" => keep(c)?,
        "pipeline-check" => pipeline_check(c)?,
        "pipeline-text" => pipeline_text(c)?,
        "throughput-text" => throughput(c)?,
        "harvest-plan" => harvest_plan(c)?,
        "harvest-task" => harvest_task(c)?,
        "epics-split" => epics_split(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `ownerless [--check]`: chain_notes' note, or pipeline's check.
fn ownerless(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--check"])?;
    let items = stdin_values()?;
    if c.flag("--check").is_some() {
        print(&(chain_view::ownerless_check(&items) + "\n"))?;
    } else if let Some(note) = chain_view::ownerless_note(&items) {
        print(&(note + "\n"))?;
    }
    Ok(())
}

/// `chain-held`: the lead-trust KPIs under their bars.
fn chain_held(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--chain", "--bars", "--trust"])?;
    let chain = lenient(&text_of(Some(need(c, "--chain")?))?);
    let held = chain_view::held(
        chain.as_ref(),
        &text_of(Some(need(c, "--bars")?))?,
        need(c, "--trust")?,
    );
    print(&(held + "\n"))?;
    Ok(())
}

/// `chain-json`: each KPI table cut to its keys.
fn chain_json(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--keys"])?;
    let keys = need(c, "--keys")?;
    let cut: Vec<Value> = stdin_values()?
        .iter()
        .map(|t| chain_view::pick_keys(t, keys))
        .collect();
    print_lines(&cut)?;
    Ok(())
}

/// `pipeline-text`: each answer with its mix, as the table or as JSON.
fn pipeline_text(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--mix", "--json"])?;
    let mix = first_at(c, "--mix")?;
    for mut pl in stdin_values()? {
        pl.put("mix", mix.clone());
        print(&if c.flag("--json").is_some() {
            pl.to_json() + "\n"
        } else {
            view::text(&pl)
        })?;
    }
    Ok(())
}

/// `harvest-plan`: canary_harvest's numbers and lists.
fn harvest_plan(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--log", "--week"])?;
    let log = std::fs::read(need(c, "--log")?).unwrap_or_default();
    let cfg = super::stdin_value()?;
    print(&harvest::plan(
        &cfg,
        &String::from_utf8_lossy(&log),
        need(c, "--week")?,
    ))?;
    Ok(())
}

/// `harvest-task`: harvest_one's task per git half.
fn harvest_task(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--id", "--project", "--week", "--pr", "--cfg"])?;
    let (pr, cfg) = (first_at(c, "--pr")?, first_at(c, "--cfg")?);
    let (id, project, week) = (need(c, "--id")?, need(c, "--project")?, need(c, "--week")?);
    for git in stdin_values()? {
        let task = harvest::task(&git, &pr, id, project, week, &cfg).map_err(Fail::Read)?;
        print(&(task.to_json() + "\n"))?;
    }
    Ok(())
}

/// The first JSON value of a text; none when it holds none that parses, as a jq that failed on it
/// gave nothing.
fn lenient(text: &str) -> Option<Value> {
    json::stream(text)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
}

/// keep: the stdin values of one type, compact, as `jq -ce 'arrays'` or `'objects'`.
fn keep(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--type"])?;
    let want: fn(&Value) -> bool = match need(c, "--type")? {
        "array" => |v| matches!(v, Value::Arr(_)),
        "object" => |v| matches!(v, Value::Obj(_)),
        t => {
            return Err(Fail::Usage(format!(
                "keep: --type is array or object, not {t}"
            )))
        }
    };
    let kept: Vec<Value> = stdin_values()?.into_iter().filter(want).collect();
    if kept.is_empty() {
        return Err(Fail::No);
    }
    print_lines(&kept)
}

/// pipeline-check: each line its kind gives over each value on stdin; exit 1 when they give none.
fn pipeline_check(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--kind", "--limits"])?;
    let kind = need(c, "--kind")?;
    let lim = match kind {
        "chain-lag" => json_flag(c, "--limits")?,
        "age" | "mix" => Value::Null,
        k => return Err(Fail::Usage(format!("pipeline-check: no kind {k}"))),
    };
    let mut lines = Vec::new();
    for v in stdin_values()? {
        match kind {
            "age" => lines.extend(view::check_age(&v)),
            "mix" => lines.extend(view::check_mix(&v)),
            _ => lines.extend(view::check_lag(&v, &lim)),
        }
    }
    if lines.is_empty() {
        return Err(Fail::No);
    }
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// throughput-text: cmd_throughput's report over the reads its flags name.
fn throughput(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--from", "--to", "--at", "--snap", "--merges", "--queue", "--runs", "--ledger",
        ],
    )?;
    let epoch = |f: &str| -> Result<f64, Fail> {
        need(c, f)?
            .parse()
            .map_err(|_| Fail::Usage(format!("throughput-text: {f} is a number")))
    };
    let snap = lenient(&text_of(Some(need(c, "--snap")?))?).unwrap_or(Value::Null);
    let queue = lenient(&text_of(Some(need(c, "--queue")?))?).unwrap_or(Value::Null);
    let merges = text_of(Some(need(c, "--merges")?))?;
    let runs = match need(c, "--ledger")? {
        "read" => Some(text_of(Some(need(c, "--runs")?))?),
        "missing" => None,
        l => return Err(Fail::Usage(format!("throughput-text: no ledger state {l}"))),
    };
    let reads = Reads {
        from: epoch("--from")?,
        to: epoch("--to")?,
        live: need(c, "--at")? == "now",
        snap: &snap,
        merges: &merges,
        runs: runs.as_deref(),
        queue: &queue,
    };
    print(&throughput_view::text(&reads).map_err(Fail::Read)?)
}

/// epics-split: each project's scores appended to its `epics/scores.jsonl` under --dir.
fn epics_split(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--dir"])?;
    let dir = std::path::Path::new(need(c, "--dir")?);
    for (project, lines) in forecast::score_files(&stdin_values()?) {
        let epics = dir.join(&project).join("epics");
        let path = epics.join("scores.jsonl");
        std::fs::create_dir_all(&epics)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
            })
            .and_then(|mut f| f.write_all(lines.as_bytes()))
            .map_err(|e| Fail::Read(format!("{}: {e}", path.display())))?;
    }
    Ok(())
}
