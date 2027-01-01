//! Moments in time and their RFC 3339 text, which the record, the reports and the queue stamp. jiff
//! alone would write a zone name in brackets after a local time and `Z` at a zero offset; a stamp is
//! compared as text in places, so it keeps the one form it always had. A day is [`agent_core::day`],
//! and epoch seconds are [`agent_core::now`].

use agent_core::day::{self, Day};
use jiff::{civil::DateTime, fmt::temporal::Pieces, tz::TimeZone, Timestamp, ZonedDateTime};

/// The moment `s` names, in the offset it is written with (`-08:00`, `-0800` or `Z`); none for text
/// with no time of day or no offset.
pub(crate) fn parse(s: &str) -> Option<ZonedDateTime> {
    let p = Pieces::parse(s).ok()?;
    let offset = p.to_numeric_offset()?;
    let at = offset.to_timestamp(DateTime::from_parts(p.date(), p.time()?));
    Some(at.ok()?.to_zoned_datetime(offset.to_time_zone()))
}

/// The instant `s` names ([`parse`]), for a reader that compares or counts and has no use for the offset.
pub(crate) fn instant(s: &str) -> Option<Timestamp> {
    parse(s).map(|t| t.timestamp())
}

/// `at` in its own offset: no fraction, or 3, 6 or 9 digits of it, then `-08:00`, `+00:00` in UTC.
pub(crate) fn text(at: &ZonedDateTime) -> String {
    let fraction = match at.subsec_nanosecond() {
        0 => "",
        n if n % 1_000_000 == 0 => "%.3f",
        n if n % 1_000 == 0 => "%.6f",
        _ => "%.9f",
    };
    at.strftime(&format!("%Y-%m-%dT%H:%M:%S{fraction}%:z"))
        .to_string()
}

/// Now as [`text`], in this machine's zone.
pub(crate) fn now_text() -> String {
    text(&ZonedDateTime::now())
}

/// The local day `at` falls on.
pub(crate) fn day(at: Timestamp) -> Day {
    day::of(at.to_zoned_datetime(TimeZone::system()).datetime())
}

/// The local day of a unix epoch; none past the years a moment can hold.
pub(crate) fn epoch_day(epoch: i64) -> Option<Day> {
    Timestamp::from_second(epoch).ok().map(day)
}

/// The instant this machine's clocks read `local`. A time a clock change repeats is the first of
/// the two; a time it skips moves forward by the change, so a skipped 02:30 is 03:30.
pub(crate) fn of_local(local: DateTime) -> Option<Timestamp> {
    in_zone(local, &TimeZone::system())
}

fn in_zone(local: DateTime, tz: &TimeZone) -> Option<Timestamp> {
    tz.to_timestamp(local).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los Angeles by rule, so the tests need no zone files.
    fn la() -> TimeZone {
        TimeZone::posix("PST8PDT,M3.2.0,M11.1.0").unwrap()
    }

    /// Each text is the form the chrono build wrote, and comes back unchanged with its offset.
    #[test]
    fn a_stamp_keeps_its_text_and_its_offset() {
        for s in [
            "2026-12-30T23:04:22.474685361-08:00",
            "2026-07-13T12:17:29.204435-07:00",
            "2026-07-13T12:17:29.200-07:00",
            "2026-07-13T12:17:29-07:00",
            "2026-12-31T07:04:22.474685361+00:00",
            "2026-12-31T12:34:22+05:30",
        ] {
            assert_eq!(text(&parse(s).expect(s)), s);
        }
        // `Z` reads as the zero offset, written out.
        assert_eq!(
            text(&parse("2026-12-31T07:04:22Z").unwrap()),
            "2026-12-31T07:04:22+00:00"
        );
    }

    #[test]
    fn a_named_zone_writes_its_offset_and_no_name() {
        let at = instant("2026-11-01T09:30:00Z").unwrap();
        assert_eq!(
            text(&at.to_zoned_datetime(la())),
            "2026-11-01T01:30:00-08:00"
        );
        let hour_before = instant("2026-11-01T08:30:00Z").unwrap();
        assert_eq!(
            text(&hour_before.to_zoned_datetime(la())),
            "2026-11-01T01:30:00-07:00"
        );
        assert!(!now_text().contains('['));
    }

    #[test]
    fn stamps_compare_by_instant_whatever_their_offset() {
        assert_eq!(
            instant("2026-11-24T07:02:00-08:00"),
            instant("2026-11-24T15:02:00Z")
        );
        assert_eq!(
            instant("2026-11-24T07:02:00-0800"),
            instant("2026-11-24T15:02:00Z")
        );
        assert!(instant("2026-11-24T07:02:00-08:00") > instant("2026-11-24T07:02:00-07:00"));
    }

    #[test]
    fn text_that_names_no_instant_is_none() {
        for s in [
            "",
            "soon",
            "2026-11-24",
            "2026-11-24T07:02:00",
            "2026-02-30T07:02:00Z",
            "2026-11-24T07:02:00Z later",
        ] {
            assert_eq!(parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn a_local_time_a_clock_change_repeats_is_its_first_pass_and_a_skipped_one_moves_on() {
        let at = |s: &str| in_zone(s.parse().unwrap(), &la()).unwrap();
        let z = |s: &str| instant(s).unwrap();
        assert_eq!(at("2026-11-01T01:30:00"), z("2026-11-01T01:30:00-07:00"));
        assert_eq!(at("2026-03-08T02:30:00"), z("2026-03-08T03:30:00-07:00"));
        assert_eq!(at("2026-12-01T00:00:00"), z("2026-12-01T00:00:00-08:00"));
    }

    #[test]
    fn an_epoch_past_every_year_has_no_day() {
        assert_eq!(epoch_day(i64::MAX), None);
        assert!(epoch_day(0).is_some());
    }
}
