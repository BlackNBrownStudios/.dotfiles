//! The period table's day rows read against the queue: landed items, $ per PR and the fleet
//! share, which `costs::day_work` answers per day.

use super::{pct, Day, History};
use crate::display::Shown;
use agent_core::fmt::usd_est;

/// What the queue says of one day: the items that landed on it, and the dollars of its session
/// rows whose work class is the fleet's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DayWork {
    /// None when the queue read failed: unknown, never 0.
    pub landed: Option<u64>,
    pub fleet_usd: f64,
}

/// Fill the day rows' landed, $ per PR and fleet share from `work`, which answers None for a day
/// the queue read did not cover (its row keeps `-`, as landed and $ per PR do when `landed` is
/// None). `all` is what `build` was given; the day rows are its newest priced days, newest first.
pub fn with_work(h: &mut History, all: &[Day], work: impl Fn(&Day) -> Option<DayWork>) {
    let newest = all.iter().rev().filter(|d| d.usd > 0.0);
    let rows = h.rows.iter_mut().filter(|r| r.kind == "day");
    for (r, d) in rows.zip(newest) {
        let Some(w) = work(d).filter(|_| d.date.get(5..) == Some(r.when.as_str())) else {
            continue;
        };
        if let Some(landed) = w.landed {
            r.landed = Shown::chip(&landed.to_string());
            if landed > 0 {
                r.per_pr = Shown::chip(&usd_est(d.usd / landed as f64));
            }
        }
        if !d.sessions.is_empty() {
            r.fleet = Shown::chip(&format!(
                "{:.0}%",
                pct(w.fleet_usd, d.usd).clamp(0.0, 100.0)
            ));
        }
    }
}
