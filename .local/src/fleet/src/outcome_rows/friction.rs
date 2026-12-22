//! The ONE ranking every reader uses: a sort key for "look at this session first", not a grade (an
//! idle session scores 0 like a perfect one). A revert undoes shipped work (5); a PR closed unmerged
//! or a written-down correction is redirected work (2); an interrupt, rejected tool call, API error,
//! shepherd nudge or CI red before a merge is friction (1): pipeline-eval found nudges and reds are
//! rework worth scoring. `tool_errors` stay out: failed commands are how work gets done. Minutes,
//! cost and escalations stay on the card and out of the sum: they measure size, not friction.
//!
//! Until `run`'s Langfuse push is native (P11), session-outcomes.sh sums the same terms for it.

use fleet_base::json::{self, Value};

/// Each term's weight, the path of its count in the row, and its words. The sum and the words both
/// come from this list, so they always agree.
pub const TERMS: &[(f64, &[&str], &str)] = &[
    (5.0, &["reverted_7d"], "reverted"),
    (2.0, &["prs_closed_unmerged"], "closed unmerged"),
    (2.0, &["corrections", "lessons_written"], "lessons written"),
    (1.0, &["corrections", "interrupts"], "interrupts"),
    (1.0, &["hard_errors", "denied"], "denied"),
    (1.0, &["hard_errors", "api_error"], "API errors"),
    (1.0, &["delivery", "nudges"], "nudges"),
    (
        1.0,
        &["delivery", "merged", "ci_reds"],
        "CI reds before merge",
    ),
];

fn count(row: &Value, path: &[&str]) -> f64 {
    path.iter().fold(row, |v, key| v.at(key)).f()
}

pub fn sum(row: &Value) -> f64 {
    TERMS.iter().map(|(w, path, _)| w * count(row, path)).sum()
}

/// The sum term by term: `5 x 1 reverted + 2 nudges`.
pub fn why(row: &Value) -> String {
    let terms: Vec<String> = TERMS
        .iter()
        .map(|(w, path, words)| (w, count(row, path), words))
        .filter(|(_, n, _)| *n > 0.0)
        .map(|(w, n, words)| {
            let times = if *w > 1.0 {
                format!("{} x ", json::num(*w))
            } else {
                String::new()
            };
            format!("{times}{} {words}", json::num(n))
        })
        .collect();
    terms.join(" + ")
}

/// The row with its `friction` and `why`.
pub fn scored(mut row: Value) -> Value {
    let (sum, why) = (sum(&row), why(&row));
    row.put("friction", Value::Num(sum));
    row.put("why", Value::Str(why));
    row
}
