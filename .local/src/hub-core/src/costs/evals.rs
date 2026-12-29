//! fleet-bench's model rows summed for one harness and model: what a Costs cut line and a
//! Sessions > Lanes row (`agent_lanes`) show, so both read one definition of landed rate and $ per PR.

use std::collections::BTreeSet;

use super::{names_eval, takes, Eval};

/// fleet-bench's figures summed over some of its rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summed {
    /// The rows' done items, rated or not.
    pub done: u64,
    /// Landed over landed_n; None when no item was rated.
    pub landed: Option<f64>,
    pub redo: u64,
    pub reverts: u64,
    /// Real-work cost, canaries left out, over the landed items with a known cost; None when none had one, never $0.
    pub per_pr: Option<f64>,
    /// What priced the cost: `list`, `gateway` or `mixed`.
    pub src: Option<String>,
}

/// `evals` summed: counts add, and the rates are the ratio of the sums. None for no rows.
pub fn summed(evals: &[&Eval]) -> Option<Summed> {
    if evals.is_empty() {
        return None;
    }
    let sum = |f: fn(&Eval) -> u64| evals.iter().map(|e| f(e)).sum::<u64>();
    let (rated, landed) = (sum(|e| e.landed_n), sum(|e| e.landed));
    // Cost and its divisor come from the same rows: one with no cost adds to neither.
    let priced: u64 = evals
        .iter()
        .filter(|e| e.work_usd.is_some())
        .map(|e| e.priced)
        .sum();
    let cost: f64 = evals.iter().filter_map(|e| e.work_usd).sum();
    let srcs: BTreeSet<&str> = evals
        .iter()
        .map(|e| e.source.as_str())
        .filter(|s| !s.is_empty() && *s != "-")
        .collect();
    Some(Summed {
        done: sum(|e| e.done),
        landed: (rated > 0).then(|| landed as f64 / rated as f64),
        redo: sum(|e| e.redo),
        reverts: sum(|e| e.reverts),
        per_pr: (priced > 0).then(|| cost / priced as f64),
        src: match srcs.len() {
            0 => None,
            1 => srcs.into_iter().next().map(String::from),
            _ => Some("mixed".into()),
        },
    })
}

/// Whether a fleet-bench row is one harness and model's: its run type takes the harness and it
/// names the model by its `alias` or its whole name (`names_eval`). A blank alias joins none.
pub fn joins(e: &Eval, harness: &str, alias: &str, model: &str) -> bool {
    takes(e, harness) && names_eval(e, alias, model)
}

/// The fleet-bench rows of one harness and model (`joins`).
pub fn evals_of<'a>(evals: &'a [Eval], harness: &str, alias: &str, model: &str) -> Vec<&'a Eval> {
    evals
        .iter()
        .filter(|e| joins(e, harness, alias, model))
        .collect()
}
