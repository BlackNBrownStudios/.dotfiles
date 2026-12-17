//! What each class of CI run (`gate`, `full`, `release`, ...) cost: runs, runner hours and dollars
//! over the last 24 hours and the whole 30-day window, computed on read from the run rows
//! `schedules-sync` priced (`Run::cost_min`, `Run::cost_usd`). Nothing here prices a run, so a rate
//! is an edit of `.config/ci/run-classes.toml` and the next pass reprices the ledger.
//!
//! A run is counted by when it started. Three states of a run's cost are kept apart, never summed
//! into one number: priced (its dollars add up), unpriced (it has minutes and no rate: the minutes
//! are said, never $0) and not fetched (its job record is not complete yet: counted as a run, with
//! no minutes).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Run, RECENT_SECS};
use crate::display::Shown;
use crate::run_detail::money_text;

/// One class's totals over one span of time.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Window {
    pub runs: usize,
    /// Runs among them whose job record was complete, so their minutes are counted.
    pub fetched: usize,
    pub runner_min: f64,
    /// The dollars of the runs that have a price; none when no run has one.
    pub cost_usd: Option<f64>,
    /// Minutes of the fetched runs that have no price.
    pub unpriced_min: f64,
    /// `words()` as a note, so no surface words the totals again.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub says: Shown,
}

impl Window {
    fn add(&mut self, r: &Run) {
        self.runs += 1;
        let Some(min) = r.cost_min else { return };
        self.fetched += 1;
        self.runner_min += min;
        match r.cost_usd {
            Some(c) => self.cost_usd = Some(self.cost_usd.unwrap_or(0.0) + c),
            // No minutes cost nothing at any rate: a run that never started is $0, not unknown.
            None if min == 0.0 => self.cost_usd = Some(self.cost_usd.unwrap_or(0.0)),
            None => self.unpriced_min += min,
        }
    }

    pub fn runner_hours(&self) -> f64 {
        self.runner_min / 60.0
    }

    /// `12 runs, 4.2h, $3.10`; the dollars read `-` when nothing is priced, `+ 40m no rate` for
    /// the unpriced rest, and `(3 not fetched)` for runs with no job record yet.
    pub fn words(&self) -> String {
        let mut out = format!(
            "{}, {:.1}h, {}",
            agent_core::fmt::counted(self.runs, "run"),
            self.runner_hours(),
            money_text(self.cost_usd, self.unpriced_min)
        );
        if self.fetched < self.runs {
            out.push_str(&format!(" ({} not fetched)", self.runs - self.fetched));
        }
        out
    }
}

/// One class of runs: its totals over the last 24 hours and the whole window.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct ClassTotal {
    pub class: String,
    pub day: Window,
    pub month: Window,
}

/// The classes' totals, the one that used the most runner time over the window first, then by
/// name so the table never reshuffles between reads.
pub fn class_totals(rows: &[Run], now: i64) -> Vec<ClassTotal> {
    let mut by: BTreeMap<&str, ClassTotal> = BTreeMap::new();
    for r in rows {
        let class = r.class_label();
        let t = by.entry(class).or_insert_with(|| ClassTotal {
            class: class.to_string(),
            ..Default::default()
        });
        t.month.add(r);
        if now - r.started < RECENT_SECS {
            t.day.add(r);
        }
    }
    let mut out: Vec<ClassTotal> = by.into_values().collect();
    for t in &mut out {
        t.day.says = Shown::note(&t.day.words());
        t.month.says = Shown::note(&t.month.words());
    }
    out.sort_by(|a, b| {
        b.month
            .runner_min
            .total_cmp(&a.month.runner_min)
            .then_with(|| a.class.cmp(&b.class))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_794_000_000;

    fn run(class: &str, age: i64, cost: Option<(f64, Option<f64>)>) -> Run {
        Run {
            class: class.into(),
            started: NOW - age,
            cost_min: cost.map(|c| c.0),
            cost_usd: cost.and_then(|c| c.1),
            ..Default::default()
        }
    }

    #[test]
    fn a_class_totals_its_runs_over_a_day_and_the_window() {
        let rows = [
            run("gate", 600, Some((30.0, Some(0.24)))),
            run("gate", 2 * 86400, Some((90.0, Some(0.72)))),
            run("full", 600, Some((120.0, Some(0.0)))),
        ];
        let t = class_totals(&rows, NOW);
        let names: Vec<&str> = t.iter().map(|c| c.class.as_str()).collect();
        assert_eq!(names, ["full", "gate"], "most runner time first");
        let gate = &t[1];
        assert_eq!((gate.day.runs, gate.month.runs), (1, 2));
        assert_eq!(gate.day.runner_min, 30.0);
        assert_eq!(gate.month.runner_min, 120.0);
        assert_eq!(gate.month.runner_hours(), 2.0);
        assert!((gate.month.cost_usd.unwrap() - 0.96).abs() < 1e-9);
        assert_eq!(gate.month.words(), "2 runs, 2.0h, $0.96");
    }

    #[test]
    fn a_run_with_minutes_and_no_rate_is_minutes_never_zero_dollars() {
        let rows = [
            run("release", 600, Some((45.0, None))),
            run("checks", 600, Some((5.0, Some(0.04)))),
            run("checks", 700, Some((20.0, None))),
        ];
        let t = class_totals(&rows, NOW);
        let release = t.iter().find(|c| c.class == "release").unwrap();
        assert_eq!(release.month.cost_usd, None, "nothing priced is not $0");
        assert_eq!(release.month.words(), "1 run, 0.8h, 45m no rate");
        let checks = t.iter().find(|c| c.class == "checks").unwrap();
        assert_eq!(checks.month.words(), "2 runs, 0.4h, $0.04 + 20m no rate");
    }

    #[test]
    fn a_run_whose_jobs_were_not_fetched_is_a_run_with_no_minutes() {
        let rows = [
            run("gate", 600, None),
            run("gate", 700, Some((10.0, Some(0.08)))),
        ];
        let t = class_totals(&rows, NOW);
        assert_eq!(t[0].month.fetched, 1);
        assert_eq!(t[0].month.words(), "2 runs, 0.2h, $0.08 (1 not fetched)");
        let none = class_totals(&[run("gate", 600, None)], NOW);
        assert_eq!(none[0].month.words(), "1 run, 0.0h, - (1 not fetched)");
    }

    #[test]
    fn a_run_that_never_started_cost_nothing_and_says_so() {
        let t = class_totals(&[run("gate", 600, Some((0.0, None)))], NOW);
        assert_eq!(t[0].month.says.text(), "1 run, 0.0h, $0.00");
    }

    #[test]
    fn a_row_with_no_class_is_unclassed() {
        let t = class_totals(&[run("", 600, Some((1.0, Some(0.0))))], NOW);
        assert_eq!(t[0].class, "unclassed");
    }
}
