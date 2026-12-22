//! Which sessions `run` observes tonight.

use super::{doc, file_rows, pr_ref, print};
use crate::call::{whole, Call};
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

pub(super) const DAY: f64 = 86_400.0;

/// When a row is final and when its rework window has passed, in days after its last update.
pub(super) struct When {
    pub now: f64,
    pub days: f64,
    pub verify_days: f64,
}

/// `due-rows SEEN ALL LANDED --now N --days N --vdays N`: SEEN is the newest outcome row of each
/// session, ALL `true` for every row, LANDED a `queue-index` file.
pub fn op(c: &Call) -> Result<i32, String> {
    let seen = file_rows(c, 0, "SEEN")?;
    let all = c.word(1, "ALL")? == "true";
    let landed = doc(c, 2, "LANDED")?;
    let when = When {
        now: whole(c, "--now")?,
        days: whole(c, "--days")?,
        verify_days: whole(c, "--vdays")?,
    };
    print(&due_rows(&c.stdin_text()?, &seen, all, &landed, &when));
    Ok(0)
}

/// The registry-shaped lines of `text` due an observation, with `final`, `rework_settled`, what the
/// last row said (prior_class, prior_system, prior_harness, prior_landed, prior_agent,
/// prior_cost_usd) and `queue_landed`, the PRs
/// the queue credits the session with. A session id on two lines (it moved project mid-life) takes the
/// newest Stop. A line that is no JSON is skipped.
pub(super) fn due_rows(
    text: &str,
    seen: &[Value],
    all: bool,
    landed: &Value,
    when: &When,
) -> Vec<Value> {
    let seen: HashMap<&str, &Value> = seen
        .iter()
        .filter_map(|r| Some((r.at("session_id").as_str()?, r)))
        .collect();
    let rows: Vec<Value> = text
        .lines()
        .filter_map(json::parse)
        .filter(|r| r.at("session_id").truthy() && r.at("updated").truthy())
        .collect();
    json::group_by(rows, |r| r.at("session_id").clone())
        .into_iter()
        .filter_map(|g| {
            let newer = |a: Value, b: Value| match json::cmp(a.at("updated"), b.at("updated")) {
                Ordering::Greater => a,
                _ => b,
            };
            let mut row = g.into_iter().reduce(newer)?;
            let sid = row.at("session_id").text();
            let prior = seen.get(sid.as_str()).copied();
            let last = prior.unwrap_or(&Value::Null);
            let credited = match landed.at(&sid).at("landed") {
                Value::Null => Value::Arr(vec![]),
                v => v.clone(),
            };
            let age = when.now - row.at("updated").f();
            row.put("final", Value::Bool(age >= when.days * DAY));
            row.put("rework_settled", Value::Bool(age >= when.verify_days * DAY));
            for (key, from) in [
                ("prior_class", "class"),
                ("prior_system", "system"),
                ("prior_harness", "harness"),
                ("prior_landed", "landed"),
                ("prior_agent", "agent"),
                ("prior_cost_usd", "cost_usd"),
            ] {
                row.put(key, last.at(from).clone());
            }
            row.put("queue_landed", credited);
            (all || prior.is_none_or(|p| due_again(&row, p, age, when))).then_some(row)
        })
        .collect()
}

/// Whether a session observed before is due once more: it went on, it is final now, its merged PRs'
/// rework window has passed, or the queue credits it with a PR its last row lacks. One that lands and
/// winds down in one turn has no Stop after the merge, so its row was written before agent-land
/// recorded the PR (ar-9125).
fn due_again(row: &Value, prior: &Value, age: f64, when: &When) -> bool {
    let reworked = prior.at("prs_merged").f() > 0.0
        && !prior.at("rework_settled").truthy()
        && row.at("rework_settled").truthy()
        && age < (when.verify_days + when.days) * DAY;
    prior.at("updated_epoch") != row.at("updated")
        || (*prior.at("final") == Value::Bool(false) && row.at("final").truthy())
        || reworked
        || landed_since(row.at("queue_landed").items(), prior)
}

/// A row's `landed` says which refs it was observed with, so a session is due once per new landing,
/// whatever the PR store says of the PR. A row from before that field is matched by repo name and
/// number in its prs, as a moved repo's PR is keyed under its new owner.
fn landed_since(credited: &[Value], prior: &Value) -> bool {
    if let Value::Arr(had) = prior.at("landed") {
        return credited.iter().any(|r| !had.contains(r));
    }
    let name = |r: &str| {
        let (repo, n) = pr_ref(r)?;
        Some((repo.rsplit('/').next()?.to_ascii_lowercase(), n as u64))
    };
    let had: HashSet<(String, u64)> = prior
        .at("prs")
        .items()
        .iter()
        .filter_map(|p| {
            name(&format!(
                "{}#{}",
                p.at("repo").text(),
                p.at("number").text()
            ))
        })
        .collect();
    credited
        .iter()
        .filter_map(|r| name(r.as_str()?))
        .any(|r| !had.contains(&r))
}
