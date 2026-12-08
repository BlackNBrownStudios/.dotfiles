//! Wall-clock strings the bash tools wrote with `date`, from libc's own calendar (gmtime_r,
//! localtime_r), so the crate needs no dependency and reads TZ as `date` does.

use std::time::{SystemTime, UNIX_EPOCH};

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: std::os::raw::c_long,
    zone: *const std::os::raw::c_char,
}

extern "C" {
    fn gmtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

/// Whole seconds since the epoch, now.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn broken_down(t: i64, local: bool) -> Tm {
    let mut tm = Tm {
        sec: 0,
        min: 0,
        hour: 0,
        mday: 1,
        mon: 0,
        year: 70,
        wday: 0,
        yday: 0,
        isdst: 0,
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    // SAFETY: both calls only write the struct we own; a null return leaves it at the epoch.
    unsafe {
        if local {
            localtime_r(&t, &mut tm);
        } else {
            gmtime_r(&t, &mut tm);
        }
    }
    tm
}

/// `date -u -Is` for `t`: `2026-12-07T21:00:05+00:00`. UTC, so lines from every host and either
/// side of a DST change compare as strings.
pub fn utc_iso(t: i64) -> String {
    let tm = broken_down(t, false);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec
    )
}

/// `date +%F` for `t`, in the local zone: the day a done item is filed under.
pub fn local_day(t: i64) -> String {
    let tm = broken_down(t, true);
    format!("{:04}-{:02}-{:02}", tm.year + 1900, tm.mon + 1, tm.mday)
}

/// jq's `todate` for `t`: `2026-12-07T21:00:05Z`.
pub fn utc_z(t: i64) -> String {
    let iso = utc_iso(t);
    format!("{}Z", &iso[..19])
}

/// jq's `hm` (`strflocaltime("%a %H:%M")`) for `t`: `Tue 13:41`, the weekday as the C and
/// English locales write it.
pub fn local_hm(t: i64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let tm = broken_down(t, true);
    let day = DAYS[tm.wday.rem_euclid(7) as usize];
    format!("{day} {:02}:{:02}", tm.hour, tm.min)
}

/// `strflocaltime("%Gw%V")` for `t`: the ISO 8601 week-based year and week, `2026w49`.
pub fn local_iso_week(t: i64) -> String {
    let tm = broken_down(t, true);
    let year = i64::from(tm.year) + 1900;
    // weeks in an ISO year: 53 when it starts on a Thursday, or a Wednesday in a leap year
    let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
    let weeks = |y: i64| if p(y) == 4 || p(y - 1) == 3 { 53 } else { 52 };
    let wday = if tm.wday == 0 { 7 } else { i64::from(tm.wday) };
    let week = (i64::from(tm.yday) + 1 - wday + 10) / 7;
    let (y, w) = if week < 1 {
        (year - 1, weeks(year - 1))
    } else if week > weeks(year) {
        (year + 1, 1)
    } else {
        (year, week)
    };
    format!("{y}w{w:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_iso_matches_date() {
        for (t, want) in [
            (0, "1970-01-01T00:00:00+00:00"),
            (1_733_605_205, "2024-12-07T21:00:05+00:00"),
            (951_782_400, "2000-02-29T00:00:00+00:00"),
        ] {
            assert_eq!(utc_iso(t), want, "t={t}");
        }
    }

    #[test]
    fn utc_z_is_jq_todate() {
        assert_eq!(utc_z(1_733_605_205), "2024-12-07T21:00:05Z");
    }

    #[test]
    fn iso_week_matches_date() {
        // noon UTC, so any zone within 11 hours keeps the day: 2021-01-03 is week 53 of 2020,
        // 2024-12-30 week 1 of 2025, 2026-12-08 week 50
        for (t, want) in [
            (1_609_675_200, "2020w53"),
            (1_735_560_000, "2025w01"),
            (1_796_731_200, "2026w50"),
            (1_704_110_400, "2024w01"),
        ] {
            assert_eq!(local_iso_week(t), want, "t={t}");
        }
    }

    #[test]
    fn local_hm_is_a_weekday_and_a_time() {
        let s = local_hm(now());
        assert_eq!(s.len(), 9, "{s}");
        assert!(
            ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].contains(&&s[..3]),
            "{s}"
        );
        assert_eq!((&s[3..4], &s[6..7]), (" ", ":"), "{s}");
    }

    #[test]
    fn local_day_is_a_date() {
        let d = local_day(now());
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
    }
}
