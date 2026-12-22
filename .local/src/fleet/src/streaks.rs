//! The one home of how a branch's CI runs read as red: which workflows are still live and each
//! live workflow's red streak. fleet-sessions (`main-state`, `pr-stuck`, `activity`) and
//! fleet-bench (`hold-streaks`) read them from here, so the rule has no twin to drift. A run is a
//! ledger row (`schedules-sync runs`): `workflowPath`, `workflowName`, `createdAt`, `status`,
//! `conclusion`, `setupOnly`, `headSha`, `event`, `headBranch`, `id`.

use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashSet;

/// The runs of each workflow that ran in the `stale_hours` before the newest run: a workflow
/// deleted or renamed stops running, and its last red must not read red for ever. Runs with no
/// `createdAt` at all leave every run in. A newest stamp that is not an ISO time is an error.
pub fn live(runs: Vec<Value>, stale_hours: f64) -> Result<Vec<Value>, String> {
    let newest = runs
        .iter()
        .map(|r| r.at("createdAt"))
        .filter(|c| c.truthy())
        .max_by(|a, b| json::cmp(a, b));
    let Some(newest) = newest else {
        return Ok(runs);
    };
    let t = clock::from_utc_iso(newest.as_str().ok_or("createdAt is not a string")?)?;
    let since = clock::utc_z((t as f64 - stale_hours * 3600.0).floor() as i64);
    let path = |r: &Value| r.at("workflowPath").to_json();
    let live: HashSet<String> = runs
        .iter()
        .filter(|r| r.at("createdAt").as_str().unwrap_or("") >= since.as_str())
        .map(path)
        .collect();
    Ok(runs
        .into_iter()
        .filter(|r| live.contains(&path(r)))
        .collect())
}

/// A run completed, more than setup, whose conclusion is one of `conclusions`.
fn completed_as(r: &Value, conclusions: &[&str]) -> bool {
    r.at("status").as_str() == Some("completed")
        && !r.at("setupOnly").truthy()
        && r.at("conclusion")
            .as_str()
            .is_some_and(|c| conclusions.contains(&c))
}

const FAILED: &[&str] = &["failure", "timed_out", "startup_failure"];

/// A run that failed its workflow: completed, more than setup, a failure, timeout or startup failure.
pub fn failed(r: &Value) -> bool {
    completed_as(r, FAILED)
}

/// A run that decided its workflow: a failure or a success. A completed run with no conclusion is
/// undecided.
fn decided(r: &Value) -> bool {
    failed(r) || completed_as(r, &["success"])
}

/// Each workflow whose newest decided run is not a success: `{workflow, red, green}`, where `red`
/// is the oldest run of the streak since its last green and `green` that green (null when the
/// window holds none). In jq's `group_by(.workflowPath)` order.
pub fn streaks(runs: &[Value]) -> Vec<Value> {
    let decided: Vec<&Value> = runs.iter().filter(|r| decided(r)).collect();
    let mut out = Vec::new();
    for group in json::group_by(decided, |r| r.at("workflowPath").clone()) {
        let mut g = json::sort_by(group, |r| r.at("createdAt").clone());
        g.reverse();
        let success = |r: &&Value| r.at("conclusion").as_str() == Some("success");
        if success(&g[0]) {
            continue;
        }
        let green = g.iter().position(success);
        let red = green.map_or(g[g.len() - 1], |i| g[i - 1]);
        out.push(Value::obj(vec![
            ("workflow", red.at("workflowName").clone()),
            ("red", red.clone()),
            ("green", green.map_or(Value::Null, |i| g[i].clone())),
        ]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(path: &str, conclusion: &str, minute: u32) -> Value {
        json::parse(&format!(
            r#"{{"workflowPath":"{path}","workflowName":"{path}","status":"completed","conclusion":"{conclusion}","createdAt":"2026-12-01T10:{minute:02}:00Z","headSha":"s{minute}"}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_streak_starts_after_the_last_green() {
        let runs = vec![
            run("a", "success", 1),
            run("a", "failure", 2),
            run("a", "failure", 3),
            run("b", "success", 4),
        ];
        let s = streaks(&runs);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].at("workflow").as_str(), Some("a"));
        assert_eq!(s[0].at("red").at("headSha").as_str(), Some("s2"));
        assert_eq!(s[0].at("green").at("headSha").as_str(), Some("s1"));
    }

    #[test]
    fn no_green_in_the_window_reads_the_oldest_red() {
        let s = streaks(&[run("a", "failure", 2), run("a", "timed_out", 5)]);
        assert_eq!(s[0].at("red").at("headSha").as_str(), Some("s2"));
        assert!(matches!(s[0].at("green"), Value::Null));
    }

    #[test]
    fn undecided_and_setup_only_runs_do_not_count() {
        let mut setup = run("a", "failure", 6);
        setup.put("setupOnly", Value::Bool(true));
        let cancelled = run("a", "cancelled", 7);
        let s = streaks(&[run("a", "success", 1), setup, cancelled]);
        assert!(s.is_empty());
    }

    #[test]
    fn a_workflow_quiet_past_the_window_is_not_live() {
        let mut old = run("old", "failure", 0);
        old.put("createdAt", Value::Str("2026-11-01T00:00:00Z".into()));
        let runs = vec![old, run("a", "failure", 1)];
        let kept = live(runs.clone(), 72.0).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(live(runs, 10_000.0).unwrap().len(), 2);
    }

    #[test]
    fn no_stamps_keeps_every_run_and_a_bad_one_fails() {
        let bare = json::parse(r#"{"workflowPath":"a"}"#).unwrap();
        assert_eq!(live(vec![bare.clone()], 1.0).unwrap().len(), 1);
        let mut bad = bare;
        bad.put("createdAt", Value::Str("yesterday".into()));
        assert!(live(vec![bad], 1.0).is_err());
    }
}
