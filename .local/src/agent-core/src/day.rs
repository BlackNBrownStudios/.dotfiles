//! Calendar days: what a day is, its text form and the arithmetic on it, in one place. [`Day`]
//! names the date library's own type, so a caller that uses only these functions does not change
//! when the library does (chrono today; jiff once every caller is here, ar-12361).
//! An instant is not a day: epoch seconds are [`crate::now`].

use chrono::{Datelike, NaiveDate, TimeDelta};
use jiff::civil::{Date, DateTime, Time};

/// A calendar day with no time and no zone. Build, read and move one with this module's functions.
pub type Day = NaiveDate;

/// How a day is written in notes, boards and logs: `2026-07-02`.
const TEXT: &str = "%Y-%m-%d";

/// The days this module makes, years 0 to 9999: the four-digit years [`text`] can write.
const FIRST: Day = NaiveDate::from_ymd_opt(0, 1, 1).expect("January 1st is in every year");
const LAST: Day = NaiveDate::from_ymd_opt(9999, 12, 31).expect("December 31st is in every year");

/// 1970-01-01, the day a count of days starts from. Named because a library's default day is not
/// always this one.
pub const EPOCH: Day = NaiveDate::from_ymd_opt(1970, 1, 1).expect("1970-01-01 is a day");

/// A day of the week, in order from Monday: `as i64` is how many days since Monday.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

/// The day `year`-`month`-`day`; none when the calendar has no such day.
pub fn new(year: i32, month: u32, day: u32) -> Option<Day> {
    NaiveDate::from_ymd_opt(year, month, day).filter(in_range)
}

/// The day `s` writes as `2026-07-02`; none for any other text.
pub fn parse(s: &str) -> Option<Day> {
    parse_as(s, TEXT)
}

/// The day `s` writes in the strftime form `fmt`, which must name a year, a month and a day. A
/// two-digit year (`%y`) is 1970 to 2069.
pub fn parse_as(s: &str, fmt: &str) -> Option<Day> {
    NaiveDate::parse_from_str(s, fmt).ok().filter(in_range)
}

/// `day` as `2026-07-02`.
pub fn text(day: Day) -> String {
    text_as(day, TEXT)
}

/// `day` in the strftime form `fmt`, which names no time of day.
pub fn text_as(day: Day, fmt: &str) -> String {
    day.format(fmt).to_string()
}

/// Today in this machine's zone.
pub fn today() -> Day {
    chrono::Local::now().date_naive()
}

/// The day `n` days after `day`, before it when `n` is negative; it stops at the first or last day
/// of the years 0 to 9999.
pub fn add(day: Day, n: i64) -> Day {
    let end = if n < 0 { FIRST } else { LAST };
    TimeDelta::try_days(n)
        .and_then(|d| day.checked_add_signed(d))
        .map_or(end, |d| d.clamp(FIRST, LAST))
}

/// How many days `to` is after `from`, negative when it is before.
pub fn between(from: Day, to: Day) -> i64 {
    (to - from).num_days()
}

/// The year, month and day of the month of `day`.
pub fn parts(day: Day) -> (i32, u32, u32) {
    (day.year(), day.month(), day.day())
}

/// Which day of the week `day` is.
pub fn weekday(day: Day) -> Weekday {
    match day.weekday() {
        chrono::Weekday::Mon => Weekday::Mon,
        chrono::Weekday::Tue => Weekday::Tue,
        chrono::Weekday::Wed => Weekday::Wed,
        chrono::Weekday::Thu => Weekday::Thu,
        chrono::Weekday::Fri => Weekday::Fri,
        chrono::Weekday::Sat => Weekday::Sat,
        chrono::Weekday::Sun => Weekday::Sun,
    }
}

/// The local date and time `time` on `day`, in no zone yet: the caller that gives it one chooses
/// what a time skipped or repeated by a clock change means.
pub fn at(day: Day, time: Time) -> DateTime {
    let (y, m, d) = parts(day.clamp(FIRST, LAST));
    Date::new(y as i16, m as i8, d as i8)
        .expect("a day of the years 0 to 9999 is one in both libraries")
        .to_datetime(time)
}

/// The day a local date and time falls on.
pub fn of(at: DateTime) -> Day {
    NaiveDate::from_ymd_opt(at.year().into(), at.month() as u32, at.day() as u32)
        .expect("chrono's years hold all of jiff's")
}

fn in_range(day: &Day) -> bool {
    (FIRST..=LAST).contains(day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        parse(s).unwrap()
    }

    #[test]
    fn the_text_form_reads_back_as_the_same_day() {
        for s in [
            "2026-07-02",
            "2024-02-29",
            "1970-01-01",
            "0000-01-01",
            "9999-12-31",
        ] {
            assert_eq!(text(d(s)), s);
            // A message that writes a day with `{day}` gets the same form.
            assert_eq!(d(s).to_string(), s);
        }
        assert_eq!(new(2026, 7, 2), Some(d("2026-07-02")));
        assert_eq!(parts(d("2026-07-02")), (2026, 7, 2));
    }

    #[test]
    fn a_month_or_day_without_its_zero_is_read() {
        assert_eq!(parse("2026-7-2"), Some(d("2026-07-02")));
    }

    #[test]
    fn text_that_is_not_one_real_day_is_none() {
        for s in [
            "",
            "2026-07",
            "2026-02-29",
            "2026-13-01",
            "2026-07-00",
            "2026-07-02 ",
            "2026-07-02T09:30",
            "2026/07/02",
            "+12026-07-02",
            "soon",
        ] {
            assert_eq!(parse(s), None, "{s:?}");
        }
        assert_eq!(new(2026, 2, 29), None);
        assert_eq!(new(10_000, 1, 1), None);
        assert_eq!(new(-1, 1, 1), None);
    }

    #[test]
    fn the_short_forms_of_the_board_tags_hold() {
        // `#d261112`, `#c1026` and the headings that name the weekday.
        assert_eq!(parse_as("261112", "%y%m%d"), Some(d("2026-11-12")));
        assert_eq!(parse_as("000229", "%y%m%d"), Some(d("2000-02-29")));
        assert_eq!(parse_as("260229", "%y%m%d"), None);
        assert_eq!(parse_as("680101", "%y%m%d"), Some(d("2068-01-01")));
        assert_eq!(parse_as("690101", "%y%m%d"), Some(d("2069-01-01")));
        assert_eq!(parse_as("700101", "%y%m%d"), Some(d("1970-01-01")));
        let day = d("2026-07-02");
        assert_eq!(text_as(day, "%y%m%d"), "260702");
        assert_eq!(text_as(day, "%m%d"), "0702");
        assert_eq!(text_as(day, "%a %m-%d"), "Thu 07-02");
        assert_eq!(text_as(day, "%b %-d"), "Jul 2");
        // The ISO week, whose year is not always the day's.
        assert_eq!(text_as(day, "%G-W%V"), "2026-W27");
        assert_eq!(text_as(d("2027-01-01"), "%G-W%V"), "2026-W53");
    }

    #[test]
    fn adding_days_crosses_months_leap_days_and_clock_changes() {
        assert_eq!(add(d("2026-12-31"), 1), d("2027-01-01"));
        assert_eq!(add(d("2024-02-28"), 1), d("2024-02-29"));
        assert_eq!(add(d("2026-03-01"), -1), d("2026-02-28"));
        // Los Angeles skips an hour on 2026-03-08 and repeats one on 2026-11-01; a day is a day.
        assert_eq!(add(d("2026-03-07"), 2), d("2026-03-09"));
        assert_eq!(between(d("2026-03-07"), d("2026-03-09")), 2);
        assert_eq!(between(d("2026-11-02"), d("2026-10-31")), -2);
    }

    #[test]
    fn adding_days_stops_at_the_first_and_last_day() {
        for n in [1, 1 << 40, i64::MAX] {
            assert_eq!(text(add(d("9999-12-31"), n)), "9999-12-31");
            assert_eq!(text(add(d("0000-01-01"), -n)), "0000-01-01");
        }
    }

    #[test]
    fn the_epoch_day_is_where_civil_days_count_from() {
        assert_eq!(text(EPOCH), "1970-01-01");
        assert_eq!(
            between(EPOCH, d("2026-07-02")),
            crate::days_from_civil(2026, 7, 2)
        );
    }

    #[test]
    fn a_week_runs_monday_to_sunday() {
        use Weekday::*;
        let monday = d("2026-06-29");
        let week: Vec<Weekday> = (0..7).map(|n| weekday(add(monday, n))).collect();
        assert_eq!(week, [Mon, Tue, Wed, Thu, Fri, Sat, Sun]);
        assert!(week.iter().zip(0..).all(|(w, n)| *w as i64 == n));
    }

    #[test]
    fn a_day_at_a_time_keeps_both_and_gives_the_day_back() {
        // 02:30 does not exist in Los Angeles that day: with no zone it still stands as written.
        let t = at(d("2026-03-08"), Time::constant(2, 30, 0, 0));
        assert_eq!(t.to_string(), "2026-03-08T02:30:00");
        assert_eq!(of(t), d("2026-03-08"));
        for s in ["0000-01-01", "9999-12-31"] {
            assert_eq!(of(at(d(s), Time::midnight())), d(s));
        }
    }

    #[test]
    fn today_is_the_day_of_the_local_clock() {
        // Read on both sides, so a midnight between the reads does not fail it.
        let local = || of(jiff::ZonedDateTime::now().datetime());
        let before = local();
        let today = today();
        assert!((before..=local()).contains(&today));
    }
}
