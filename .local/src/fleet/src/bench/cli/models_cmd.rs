//! The models report's ops, over what kpi.sh's models_json gathers:
//!
//! - `models-json --now EPOCH --days N --escape-days N --qday EPOCH --eday EPOCH --by LIST
//!   --run-types FILE --items FILE --outcomes FILE --calls FILE --lane-log FILE --voids FILE --ci FILE
//!   --sessions FILE [--moved JSON]`: models_json's object, compact. items are models_items' cut,
//!   one JSON value a line, each tagged `canary` by the caller (a mode's `item_match` is jq), then
//!   `{"ok":true}`, whose absence fails the op (the cut died); calls is the runner call ledger's
//!   path, read with its rotations when `--by` has role and not class; outcomes outcomes_latest's rows, one per
//!   session; sessions source_attr's `.sessions`; `--moved` ci_moved's map; a lane log, voids
//!   or CI file that cannot be read has no rows.
//! - `models-table --by LIST`: the rows of models_section's table, from that object on stdin.
//! - `trainee-pool`: the pool and floor lines of `fleet-dispatch trainee-pool`, read on stdin; exits 1
//!   with nothing printed when it has no floor.
//! - `nearest-promotion --kinds FILE`: the scorecard's nearest-promotion line, from `model-lane score
//!   --dry`'s output on stdin; a class whose kind FILE (kinds.json) bars to trainees is skipped.
//! - `trainee-pairs`: the rows of trainee_section's table, from models `--by lane` on stdin; exits 1
//!   with nothing printed when no pair ran in lane trainee.
//! - `unrecorded-kpi --wide FILE`: unrecorded_model_share's object, from the 7d models report on
//!   stdin (nothing on empty stdin) and the 28d one in `--wide` (an empty file reads its 28d value
//!   null).
//! - `mode-annotate --run-types FILE --mode M`: the models stream on stdin, each item tagged with whether the
//!   mode takes it.

use super::{flags_only, moved, need, print, stdin_value, text_of, whole, Fail};
use crate::bench::{board, live, models, unrecorded};
use crate::call::Call;
use crate::calls;
use crate::clock::epoch;
use crate::json::{self, Value};
use crate::runtypes::RunTypes;
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// The ops this file answers.
const OPS: [&str; 7] = [
    "models-json",
    "models-table",
    "trainee-pool",
    "nearest-promotion",
    "trainee-pairs",
    "unrecorded-kpi",
    "mode-annotate",
];

/// The models op's exit code (the trainee ops exit 1 with nothing to print), or None for an op
/// that is not one of these.
pub(super) fn op(c: &Call) -> Option<Result<i32, Fail>> {
    OPS.contains(&c.op.as_str()).then(|| run(c))
}

fn run(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "models-json" => json_op(c)?,
        "models-table" => {
            flags_only(c, &["--by"])?;
            print(
                &models::table(&stdin_value()?, c.flag("--by").unwrap_or(""))
                    .map_err(Fail::Read)?,
            )?;
        }
        "trainee-pool" => {
            flags_only(c, &[])?;
            return text_exit(models::trainee_pool(&stdin_value()?));
        }
        "nearest-promotion" => {
            flags_only(c, &["--kinds"])?;
            let kinds = crate::kinds::read_kinds(need(c, "--kinds")?);
            print(&crate::bench::promotion::nearest_promotion(
                &text_of(None)?,
                kinds.as_deref(),
            ))?;
        }
        "trainee-pairs" => {
            flags_only(c, &[])?;
            return text_exit(models::trainee_pairs(&stdin_value()?).map_err(Fail::Read)?);
        }
        "unrecorded-kpi" => unrecorded_op(c)?,
        "mode-annotate" => {
            flags_only(c, &["--run-types", "--mode"])?;
            let rt = RunTypes::load(need(c, "--run-types")?).map_err(Fail::Read)?;
            let code = rt.annotate(need(c, "--mode")?).map_err(Fail::Read)?;
            if code != 0 {
                return Err(Fail::Read(format!("mode-annotate: jq exited {code}")));
            }
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(0)
}

/// A file's whole text, empty when it cannot be read (a log or void list that is not there).
fn text_or_empty(c: &Call, flag: &str) -> Result<String, Fail> {
    Ok(crate::outcomes::read(Path::new(need(c, flag)?)).unwrap_or_default())
}

/// The first value of a file, `{}` when it holds none or a false one (`$x[0] // {}`).
fn first_or_empty(c: &Call, flag: &str) -> Result<Value, Fail> {
    let v = super::first_at(c, flag)?;
    Ok(if v.truthy() { v } else { Value::Obj(vec![]) })
}

/// models_items' cut: its items, once its `{"ok":true}` last line says the cut exited 0.
fn cut_items(c: &Call) -> Result<Vec<Value>, Fail> {
    let mut items = board::values(Path::new(need(c, "--items")?)).map_err(Fail::Read)?;
    let ok = Value::Obj(vec![("ok".into(), Value::Bool(true))]);
    if items.last() != Some(&ok) {
        return Err(Fail::Read("models: the queue item cut failed".into()));
    }
    items.pop();
    Ok(items)
}

/// outcomes_latest's rows as `{session_id: row}`, kept to the sessions `items` name and, given
/// `subagents`, to those with a subagent run since it, and given `runners`, to the runner rows
/// updated since it. The rows are
/// read a line at a time and any other row is dropped as it is parsed, as the jq read them
/// with `inputs`, so memory follows the window and not the store (ar-9434).
fn named_outcomes(
    c: &Call,
    items: &[Value],
    subagents: Option<i64>,
    runners: Option<i64>,
) -> Result<Value, Fail> {
    let named: HashSet<&str> = items.iter().flat_map(crate::bench::items::sids).collect();
    let f = need(c, "--outcomes")?;
    let file = std::fs::File::open(f).map_err(|e| Fail::Read(format!("{f}: {e}")))?;
    let mut kept = Vec::new();
    for line in BufReader::new(file).split(b'\n') {
        let line = line.map_err(|e| Fail::Read(format!("{f}: {e}")))?;
        // jq reads a bad byte as U+FFFD; so does this.
        for r in json::stream(&String::from_utf8_lossy(&line)) {
            let (r, _) = r.map_err(|_| Fail::Read(format!("{f}: not JSON")))?;
            let runner = runners.is_some_and(|since| {
                r.at("agent").truthy()
                    && r.at("updated")
                        .as_str()
                        .and_then(epoch)
                        .is_some_and(|e| e >= since)
            });
            let ran = subagents.is_some_and(|t| models::subagent_runs(&r, t).next().is_some());
            let Some(s) = r
                .at("session_id")
                .as_str()
                .filter(|s| runner || ran || named.contains(s))
            else {
                continue;
            };
            kept.push((s.to_string(), r));
        }
    }
    Ok(Value::Obj(kept))
}

/// What the role split reads of the runners: since when, and the ledger's calls. A class split
/// and one with no role have neither. A ledger read in part is counted, and said on stderr.
fn runners(c: &Call, by: &str, now: i64, days: &Value) -> (Option<i64>, Vec<Value>) {
    let split = |w: &str| by.split(',').any(|b| b == w);
    if !split("role") || split("class") {
        return (None, Vec::new());
    }
    let (calls, why) = calls::made(Path::new(c.flag("--calls").unwrap_or("")));
    if let Some(why) = why {
        eprintln!("models: the call ledger is partial: {why}");
    }
    (Some(models::window_start(now, days)), calls)
}

fn json_op(c: &Call) -> Result<(), Fail> {
    flags_only(
        c,
        &[
            "--now",
            "--days",
            "--escape-days",
            "--qday",
            "--eday",
            "--by",
            "--run-types",
            "--items",
            "--outcomes",
            "--calls",
            "--lane-log",
            "--voids",
            "--ci",
            "--sessions",
            "--moved",
        ],
    )?;
    let rt = models::RunTypes::load(Path::new(need(c, "--run-types")?)).map_err(Fail::Read)?;
    let num = |flag: &str| {
        json::parse(need(c, flag)?)
            .filter(|v| v.as_f64().is_some())
            .ok_or_else(|| format!("{}: {flag} is a number", c.op))
    };
    let (days, escape_days) = (num("--days")?, num("--escape-days")?);
    let items = cut_items(c)?;
    let by = c.flag("--by").unwrap_or("");
    let now: i64 = whole(c, "--now")?;
    let (since, calls) = runners(c, by, now, &days);
    let outcomes = named_outcomes(c, &items, models::subagents_since(by, now, &days), since)?;
    let sessions = first_or_empty(c, "--sessions")?;
    let (lane_log, voids) = (
        text_or_empty(c, "--lane-log")?,
        text_or_empty(c, "--voids")?,
    );
    let ci = live::prefix(Path::new(need(c, "--ci")?));
    let mv = moved(c)?;
    let i = models::Inputs {
        rt: &rt,
        items: &items,
        outcomes: &outcomes,
        calls: &calls,
        lane_log: &lane_log,
        voids: &voids,
        ci: &ci,
        moved: &mv,
        sessions: &sessions,
        by,
        now,
        days: &days,
        escape_days: &escape_days,
        qday: whole(c, "--qday")?,
        eday: whole(c, "--eday")?,
    };
    print(&(models::models_json(&i).map_err(Fail::Read)?.to_json() + "\n"))
}

/// `store unrecorded-kpi`: the unrecorded_model_share object of the models reports on stdin (7d)
/// and in `--wide` (28d), nothing for an empty stdin.
fn unrecorded_op(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--wide"])?;
    match json::stream(&text_of(None)?).next().and_then(Result::ok) {
        Some((j, _)) => {
            let wide = super::first_at(c, "--wide")?;
            print(&(unrecorded::unrecorded_share(&j, &wide).to_json() + "\n"))
        }
        None => Ok(()),
    }
}

/// A trainee op's text, or exit 1 and nothing when it has none.
fn text_exit(t: Option<String>) -> Result<i32, Fail> {
    match t {
        Some(t) => print(&t).map(|()| 0),
        None => Ok(1),
    }
}
