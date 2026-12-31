//! CI runs and local Unity gates finished since local midnight: the Runners day tiles.

use super::*;

/// CI runs and local Unity gate runs finished since local midnight. A run that ended neither
/// passed, failed nor was cancelled (skipped, neutral) is in no field; `pass` is passed of
/// passed and failed (a cancel is neither), None with none of either.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Day {
    /// Passed, failed and cancelled CI runs.
    pub runs: u32,
    pub pass: Option<f64>,
    pub failed_main: u32,
    pub failed_branch: u32,
    pub cancelled: u32,
    /// `cancelled` of `runs` (here `runs` counts the cancels), to four places like `hub ci pass`,
    /// shown beside `pass`, which leaves a cancel out: None with no run. A day's `bad` is what
    /// `agent_core::ci::failed` calls a failure.
    pub cancelled_share: Option<f64>,
    pub local: u32,
    pub local_pass: Option<f64>,
    /// Whether either hourly series answered; false reads "No hourly data yet".
    pub read: bool,
}

/// `Day` from the two hourly series (`github_runs_by_hour`, `fleet_local_gate_by_hour`), each
/// row's `hour` label the epoch second its hour began; only hours from `midnight` count.
pub fn day(infra: &Infra, midnight: i64) -> Day {
    let rows = |name: &str| -> Vec<(&Series, u32)> {
        infra
            .get(name)
            .iter()
            .filter(|s| s.label("hour").parse::<i64>().is_ok_and(|h| h >= midnight))
            .map(|s| (s, s.value.unwrap_or(0.0).max(0.0).round() as u32))
            .collect()
    };
    let (ci, local) = (rows("hourly"), rows("local_hourly"));
    let sum = |v: &[(&Series, u32)], keep: &dyn Fn(&Series) -> bool| {
        v.iter()
            .filter(|(s, _)| keep(s))
            .map(|(_, n)| n)
            .sum::<u32>()
    };
    let conc = |c: &'static str| move |s: &Series| s.label("conclusion") == c;
    let ok = sum(&ci, &conc("success"));
    let bad_of = |scope: Option<&str>| {
        sum(&ci, &|s| {
            agent_core::ci::failed(s.label("conclusion"))
                && scope.is_none_or(|sc| s.label("scope") == sc)
        })
    };
    let (bad, cancelled) = (bad_of(None), sum(&ci, &conc("cancelled")));
    let (lok, lbad) = (
        sum(&local, &|s| s.label("result") == "pass"),
        sum(&local, &|s| s.label("result") != "pass"),
    );
    let share = |ok: u32, bad: u32| (ok + bad > 0).then(|| f64::from(ok) / f64::from(ok + bad));
    Day {
        runs: ok + bad + cancelled,
        pass: share(ok, bad),
        failed_main: bad_of(Some("main")),
        failed_branch: bad_of(Some("branch")),
        cancelled,
        cancelled_share: (ok + bad + cancelled > 0)
            .then(|| (f64::from(cancelled) / f64::from(ok + bad + cancelled) * 1e4).round() / 1e4),
        local: lok + lbad,
        local_pass: share(lok, lbad),
        read: !infra.get("hourly").is_empty() || !infra.get("local_hourly").is_empty(),
    }
}
