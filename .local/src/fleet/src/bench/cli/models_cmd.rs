//! The models report's ops, as cli.rs documents them: `models-json`, `models-table`,
//! `trainee-pool`, `trainee-pairs` and `parity-kpi`.

use super::{flags_only, moved, need, print, stdin_value, text_of, whole, Fail};
use crate::bench::{board, live, models, outcomes};
use crate::call::Call;
use crate::json::{self, Value};
use std::collections::HashSet;
use std::path::Path;

/// The models op: its exit code (the trainee ops exit 1 with nothing to print).
pub(super) fn op(c: &Call) -> Result<i32, Fail> {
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
        "trainee-pairs" => {
            flags_only(c, &[])?;
            return text_exit(models::trainee_pairs(&stdin_value()?).map_err(Fail::Read)?);
        }
        "parity-kpi" => parity_op(c)?,
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(0)
}

/// A file's whole text, empty when it cannot be read (a log or void list that is not there).
fn text_or_empty(c: &Call, flag: &str) -> Result<String, Fail> {
    Ok(outcomes::read(Path::new(need(c, flag)?)).unwrap_or_default())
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

/// outcomes_latest's rows as `{session_id: row}`, kept to the sessions `items` name.
fn named_outcomes(c: &Call, items: &[Value]) -> Result<Value, Fail> {
    let named: HashSet<&str> = items.iter().flat_map(models::sids).collect();
    let rows = board::values(Path::new(need(c, "--outcomes")?)).map_err(Fail::Read)?;
    Ok(Value::Obj(
        rows.into_iter()
            .filter_map(|r| {
                let s = r.at("session_id").as_str()?.to_string();
                named.contains(s.as_str()).then_some((s, r))
            })
            .collect(),
    ))
}

/// `store models-json`: the models report's JSON from the files `models_json` gathers.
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
    let outcomes = named_outcomes(c, &items)?;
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
        lane_log: &lane_log,
        voids: &voids,
        ci: &ci,
        moved: &mv,
        sessions: &sessions,
        by: c.flag("--by").unwrap_or(""),
        now: whole(c, "--now")?,
        days: &days,
        escape_days: &escape_days,
        qday: whole(c, "--qday")?,
        eday: whole(c, "--eday")?,
    };
    print(&(models::models_json(&i).map_err(Fail::Read)?.to_json() + "\n"))
}

/// `store parity-kpi`: the parity object of a models report on stdin, nothing for an empty stdin.
fn parity_op(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--min", "--run-types"])?;
    let min = json::parse(need(c, "--min")?)
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "parity-kpi: --min is a number".to_string())?;
    let rt = models::RunTypes::load(Path::new(need(c, "--run-types")?)).map_err(Fail::Read)?;
    match json::stream(&text_of(None)?)
        .next()
        .and_then(Result::ok)
        .map(|(v, _)| v)
    {
        Some(j) => print(&(models::parity(&j, min, &rt).to_json() + "\n")),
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
