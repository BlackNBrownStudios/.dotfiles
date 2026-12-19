//! Row throughput: how fast a project closes its board rows and when each open row should close,
//! from what `notes projects --stats --json` counts over the last 28 days. Session and phase time
//! is forecast.rs and sample.rs; this is the board's side of the same question, so every ETA the
//! hub and fleet-bench show is worked out in fleet-bench (ar-7996). hub-core's version ETA, its
//! project state and its row forecast all call these, and none keeps a copy.

use std::collections::HashMap;
use std::hash::Hash;

/// The net weight rate, weight closed minus weight filed per 28 days; None at or below zero, so a
/// project filing as fast as it closes reads never on every reader (the version ETA and its room,
/// the row forecast, the project state).
pub fn net_rate(closed_28d: u32, filed_28d: u32) -> Option<u32> {
    closed_28d.checked_sub(filed_28d).filter(|n| *n > 0)
}

/// Days to close `weight` at `rate` weight per 28 days, rounded up. `rate` is above 0.
pub fn days_at(weight: u32, rate: u32) -> u32 {
    (weight * 28).div_ceil(rate)
}

/// Rows closed per week: rows closed in the last 28 days, over 4. Rounded here to the one decimal
/// a surface prints: quarters are ties, and Rust and JS break them apart, so a surface formatting
/// the raw value would read differently from the next.
pub fn pace(closed_28d: u32) -> f64 {
    (f64::from(closed_28d) * 2.5).round() / 10.0
}

/// The day each open leaf row should close, in days from today: `rows` are `(project key,
/// weight, the project's net rate)` in the sheet's order (section, then rank). Each row closes
/// after every row of its project ahead of it: the weight ahead and its own (a weightless row
/// counts 1), at the net rate, by [`days_at`]. A row whose project has no net rate gets None,
/// never a guess. Which rows are open leaves is the caller's read of the sheet.
pub fn row_days<K: Eq + Hash>(
    rows: impl IntoIterator<Item = (K, u32, Option<u32>)>,
) -> Vec<Option<u32>> {
    let mut ahead: HashMap<K, u32> = HashMap::new();
    rows.into_iter()
        .map(|(key, weight, rate)| {
            let rate = rate?;
            let sum = ahead.entry(key).or_default();
            *sum += weight.max(1);
            Some(days_at(*sum, rate))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_net_rate_is_closes_less_filings_and_none_at_or_below_zero() {
        assert_eq!(net_rate(42, 14), Some(28));
        assert_eq!(
            net_rate(28, 28),
            None,
            "filing as fast as closing never closes"
        );
        assert_eq!(net_rate(14, 28), None);
        assert_eq!(net_rate(0, 0), None);
        assert_eq!(days_at(5, 28), 5);
        assert_eq!(days_at(6, 14), 12, "one every two days");
        assert_eq!(days_at(1, 3), 10, "rounded up");
    }

    #[test]
    fn pace_is_28_day_closes_over_four_weeks_to_one_decimal() {
        assert_eq!(pace(4), 1.0);
        assert_eq!(pace(1), 0.3, "a tie rounds up, once");
        assert_eq!(pace(0), 0.0);
    }

    #[test]
    fn row_days_adds_each_project_s_weight_ahead_and_skips_one_with_no_rate() {
        let got = row_days([
            ("a", 1, Some(28)),
            ("b", 2, Some(28)),
            ("a", 3, Some(28)),
            ("a", 0, Some(28)),
            ("c", 5, None),
        ]);
        assert_eq!(
            got,
            [Some(1), Some(2), Some(4), Some(5), None],
            "a's rows stack 1, 4, 5 (a weightless row counts 1); b starts on its own; c has no rate"
        );
    }
}
