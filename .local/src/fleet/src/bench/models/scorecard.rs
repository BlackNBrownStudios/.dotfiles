//! The per-harness parity scorecard of `fleet-bench models --by harness,account`: the cells a harness
//! or account split adds to each row, read from the done items' `end_reason` and their own sessions'
//! outcome rows.

use super::{ci_cell, cut, nf, ratio, wilson, Ctx, It, Obj};
use fleet_base::json::{count, Value};
use std::collections::BTreeMap;

/// Whether a split by `by` is the per-harness scorecard: harness or account adds the Ends, Tokens,
/// Errors and Tested cells, which read the sessions' outcome rows.
pub fn split(by: &str) -> bool {
    by.split(',').any(|d| d == "harness" || d == "account")
}

/// The scorecard's cells of one row, each closed by its bar: Ends, Tokens, Errors and Tested.
pub(super) fn cells(r: &Value) -> String {
    format!(
        " {} | {} | {} | {} |\n",
        ends_cell(r.at("ends")),
        n_cell(r.at("tokens_per_item"), r.at("tokens_n")),
        n_cell(r.at("errors_per_item"), r.at("errors_n")),
        ci_cell(r.at("tested_share"), r.at("tested_ci"), r.at("tested_n")),
    )
}

/// Why the pair's done items ended (`end_reason`, each by count; a clean close has none), and what
/// their own sessions' outcome rows record: tokens, hard errors (API errors, denials, tool errors) and
/// test runs, each per item over the items with a row that records it (n).
pub(super) fn session_fields(ctx: &Ctx, h: &str, it: &[&It]) -> Obj {
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    for e in it.iter().filter_map(|x| x.v.at("end_reason").as_str()) {
        if !e.is_empty() {
            *ends.entry(e.to_string()).or_insert(0) += 1;
        }
    }
    let (mut tokens, mut tokens_n, mut errors, mut errors_n, mut tested, mut tested_n) =
        (0.0, 0, 0.0, 0, 0, 0);
    for x in it {
        let rows: Vec<&Value> = ctx.own(h, &x.sids).iter().map(|s| ctx.orow(s)).collect();
        let sum = |f: &dyn Fn(&Value) -> Option<f64>| {
            rows.iter()
                .filter_map(|r| f(r))
                .fold(None, |a: Option<f64>, b| Some(a.unwrap_or(0.0) + b))
        };
        if let Some(t) = sum(&|r| r.at("tokens_total").as_f64()) {
            tokens += t;
            tokens_n += 1;
        }
        let hard = |r: &Value| match r.at("hard_errors") {
            Value::Obj(kv) => Some(kv.iter().filter_map(|(_, n)| n.as_f64()).sum::<f64>()),
            _ => None,
        };
        if let Some(e) = sum(&hard) {
            errors += e;
            errors_n += 1;
        }
        if let Some(t) = sum(&|r| r.at("test_runs").as_f64()) {
            tested_n += 1;
            tested += usize::from(t > 0.0);
        }
    }
    let per = |x: f64, n: usize, places: i32| {
        if n > 0 {
            cut(x / nf(n), places)
        } else {
            Value::Null
        }
    };
    vec![
        (
            "ends".into(),
            Value::Obj(ends.into_iter().map(|(k, n)| (k, count(n))).collect()),
        ),
        ("tokens_per_item".into(), per(tokens, tokens_n, 0)),
        ("tokens_n".into(), count(tokens_n)),
        ("errors_per_item".into(), per(errors, errors_n, 2)),
        ("errors_n".into(), count(errors_n)),
        ("tested_share".into(), ratio(nf(tested), nf(tested_n))),
        ("tested_n".into(), count(tested_n)),
        ("tested_ci".into(), wilson(nf(tested), nf(tested_n))),
    ]
}

/// The Ends cell: each end_reason and its count, `-` for none.
fn ends_cell(ends: &Value) -> String {
    match ends {
        Value::Obj(kv) if !kv.is_empty() => kv
            .iter()
            .map(|(k, n)| format!("{k} {}", n.text()))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "-".into(),
    }
}

/// A mean and the n it is over, as `0.5 (n 4)`; `-` for none.
fn n_cell(v: &Value, n: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        v => format!("{} (n {})", v.text(), n.text()),
    }
}
