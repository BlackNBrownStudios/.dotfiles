//! Minimal Phase-1 stats: per-operation active seconds *today*, folded from the event
//! log. Any richer stat (lap drift, weekly trends, per-op histograms) is a different
//! fold over the same log with no migration — that's the whole point of logging events.

use crate::event::{Event, EventKind};
use jiff::{Timestamp, ZonedDateTime};
use std::collections::BTreeMap;

/// Sum active (running) seconds per stopwatch that fall within today's window
/// `[midnight, now]`. Intervals are reconstructed by pairing start/resume with
/// stop/pause/reset; an interval still open at the end is closed at `now` (live tail).
/// Intervals are clamped to the today window, so a session spanning midnight is
/// counted only for its portion after midnight.
pub fn today_totals(events: &[Event], now: &ZonedDateTime) -> BTreeMap<String, i64> {
    let midnight = now
        .start_of_day()
        .expect("a day that holds a valid time has a start in jiff's range")
        .timestamp();
    let now = now.timestamp();

    // Sort a copy by timestamp so out-of-order appends (rare) don't corrupt the fold.
    let mut evs: Vec<&Event> = events.iter().collect();
    evs.sort_by_key(|e| e.ts);

    let mut running_since: BTreeMap<String, Timestamp> = BTreeMap::new();
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();

    let add = |totals: &mut BTreeMap<String, i64>, sw: &str, a: Timestamp, b: Timestamp| {
        let lo = a.max(midnight);
        let hi = b.min(now);
        if hi > lo {
            *totals.entry(sw.to_string()).or_insert(0) += hi.duration_since(lo).as_secs();
        }
    };

    for e in evs {
        match e.kind {
            EventKind::Start | EventKind::Resume => {
                running_since.insert(e.sw.clone(), e.ts);
            }
            EventKind::Stop | EventKind::Pause | EventKind::Reset => {
                if let Some(since) = running_since.remove(&e.sw) {
                    add(&mut totals, &e.sw, since, e.ts);
                }
            }
            _ => {}
        }
    }
    // Close any still-running interval at `now`.
    for (sw, since) in running_since {
        add(&mut totals, &sw, since, now);
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{tz::TimeZone, SignedDuration};

    fn ev(kind: EventKind, sw: &str, ts: Timestamp) -> Event {
        Event::new(ts, kind, sw)
    }
    fn base() -> Timestamp {
        // A fixed mid-day instant so the whole session lands inside "today".
        "2026-07-10T12:00:00-07:00".parse().unwrap()
    }
    fn at(b: Timestamp, s: i64) -> Timestamp {
        b + SignedDuration::from_secs(s)
    }
    /// Los Angeles by rule, so the tests need no zone files.
    fn la(ts: Timestamp) -> ZonedDateTime {
        ts.to_zoned_datetime(TimeZone::posix("PST8PDT,M3.2.0,M11.1.0").unwrap())
    }

    #[test]
    fn sums_a_completed_interval() {
        let b = base();
        let evs = vec![
            ev(EventKind::Start, "deep-work", at(b, 0)),
            ev(EventKind::Stop, "deep-work", at(b, 120)),
        ];
        let totals = today_totals(&evs, &la(at(b, 200)));
        assert_eq!(totals["deep-work"], 120);
    }

    #[test]
    fn counts_open_interval_up_to_now() {
        let b = base();
        let evs = vec![ev(EventKind::Start, "email", at(b, 0))];
        let totals = today_totals(&evs, &la(at(b, 45)));
        assert_eq!(totals["email"], 45);
    }

    #[test]
    fn pause_resume_only_counts_active() {
        let b = base();
        let evs = vec![
            ev(EventKind::Start, "op", at(b, 0)),
            ev(EventKind::Pause, "op", at(b, 100)),
            ev(EventKind::Resume, "op", at(b, 1000)),
            ev(EventKind::Stop, "op", at(b, 1050)),
        ];
        let totals = today_totals(&evs, &la(at(b, 2000)));
        assert_eq!(totals["op"], 150); // 100 + 50, not the 900 paused
    }

    /// The day DST ends has 25 hours: today starts at its midnight, not at now less the clock time.
    #[test]
    fn today_starts_at_midnight_on_a_dst_day() {
        let ts = |s: &str| s.parse::<Timestamp>().unwrap();
        let evs = vec![
            ev(EventKind::Start, "op", ts("2026-10-31T23:50:00-07:00")),
            ev(EventKind::Stop, "op", ts("2026-11-01T00:40:00-07:00")),
        ];
        let totals = today_totals(&evs, &la(ts("2026-11-01T12:00:00-08:00")));
        assert_eq!(totals["op"], 40 * 60);
    }
}
