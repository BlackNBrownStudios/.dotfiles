//! Ops that each replace one fleet-bench bash function whole, its body now one call to the op
//! (bash-callgraph's band 0, plan P144; canary-matrix-md joins them so a matrix cell's mark has
//! one copy). The logic lives in its domain module; an arm here reads the flags and stdin and
//! prints.

use super::{
    first_at, flags_only, known_flags, need, print, print_lines, rows_at, stdin_value, text_of,
    values_of, whole, Call, Fail,
};
use crate::bench::{forecast, kpi, review, vals};
use crate::json::Value;

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "epic-freeze" => epics(c, forecast::epic_freeze)?,
        "epic-score" => epics(c, forecast::epic_score)?,
        "baseline-pick" => baseline_pick(c)?,
        "canary-verdict" => canary_verdict(c)?,
        "canary-matrix-text" => {
            flags_only(c, &[])?;
            print(&kpi::matrix_text(&stdin_value()?))?;
        }
        "canary-matrix-md" => {
            flags_only(c, &[])?;
            print(&kpi::matrix_md(&stdin_value()?))?;
        }
        "kpi-past" => {
            flags_only(c, &[])?;
            let past = kpi::past(&stdin_value()?).map_err(Fail::Read)?;
            print(&past)?;
            if !past.is_empty() {
                return Err(Fail::No);
            }
        }
        "kv-json" => {
            flags_only(c, &[])?;
            print(&(vals::kv_json(&text_of(None)?).to_pretty() + "\n"))?;
        }
        "section-cfg" => section_cfg(c)?,
        "review-start" => review_start(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// epic-freeze and epic-score: the epics document on stdin, as of --now.
fn epics(c: &Call, f: fn(&Value, i64) -> Result<Vec<Value>, String>) -> Result<(), Fail> {
    flags_only(c, &["--now"])?;
    let t = whole::<i64>(c, "--now")?;
    print_lines(&f(&stdin_value()?, t).map_err(Fail::Read)?)
}

/// baseline-pick: the newest frozen forecast with the label, or the newest of all for `latest`.
fn baseline_pick(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--rows", "--label"])?;
    let label = need(c, "--label")?;
    let (want, latest) = (Value::Str(label.into()), label == "latest");
    let rows = rows_at(c, "--rows")?;
    match rows
        .into_iter()
        .rev()
        .find(|r| latest || r.at("label") == &want)
    {
        Some(r) => print_lines(&[r]),
        None => Err(Fail::No),
    }
}

/// section-cfg: the bash's `[ -r ]` kept, so a map it cannot open is no sections and a map it
/// cannot parse a fault.
fn section_cfg(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--map"])?;
    let out = match std::fs::File::open(need(c, "--map")?) {
        Ok(_) => review::section_cfg(&first_at(c, "--map")?).map_err(Fail::Read)?,
        Err(_) => Value::Obj(Vec::new()),
    };
    print_lines(&[out])
}

/// review-start over its settings and the pass file, which may not exist yet.
fn review_start(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now", "--win", "--max-days", "--pass"])?;
    let (t, win) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--win")?);
    let days = whole::<i64>(c, "--max-days")?;
    let pass = std::fs::read_to_string(need(c, "--pass")?).unwrap_or_default();
    print(&format!("{}\n", review::review_start(t, win, days, &pass)))
}

/// canary verdict <run>: the word, or why there is none.
fn canary_verdict(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--canary"])?;
    let run = match c.words.as_slice() {
        [r] if !r.is_empty() => r,
        _ => {
            return Err(Fail::Usage(
                "usage: fleet-bench canary verdict <run>".into(),
            ))
        }
    };
    let file = need(c, "--canary")?;
    if std::fs::metadata(file).map_or(true, |m| m.len() == 0) {
        eprintln!("fleet-bench: canary verdict: no run is scored yet");
        return Err(Fail::No);
    }
    let rows = values_of(c, "--canary").ok();
    match rows.and_then(|k| kpi::canary_verdict(k, run)) {
        Some(v) => print(&format!("{v}\n")),
        None => {
            eprintln!("fleet-bench: canary verdict: {run} has no score");
            Err(Fail::No)
        }
    }
}
