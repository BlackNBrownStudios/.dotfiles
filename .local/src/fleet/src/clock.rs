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

/// jq's `strflocaltime("%Y-%m-%dT%H:%M:%S%z")` for `t`: local time with its offset,
/// `2026-12-08T09:50:46-0800`, the `iso` fleet-bench stamps an estimate with.
pub fn local_iso(t: i64) -> String {
    let tm = broken_down(t, true);
    let off = tm.gmtoff;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}{:02}",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec,
        if off < 0 { '-' } else { '+' },
        off.abs() / 3600,
        off.abs() % 3600 / 60
    )
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` (strptime's `%Y-%m-%d`, then timegm, which carries a
/// day past its month into the next).
pub fn day_num(s: &str) -> Option<i64> {
    let shape = s.len() == 10
        && s.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if !shape {
        return None;
    }
    let (y, m, dd): (i64, i64, i64) = (
        s[0..4].parse().ok()?,
        s[5..7].parse().ok()?,
        s[8..10].parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&dd) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// jq's `fromdateiso8601`: `%Y-%m-%dT%H:%M:%SZ` (glibc strptime: 1 to 2 digits a field, 4 for the
/// year) as UTC seconds; anything else fails.
pub fn from_utc_iso(s: &str) -> Result<i64, String> {
    let bad = || format!("date \"{s}\" does not match format \"%Y-%m-%dT%H:%M:%SZ\"");
    let (date, time) = s
        .strip_suffix('Z')
        .and_then(|r| r.split_once('T'))
        .ok_or_else(bad)?;
    let part = |p: &str, max: usize| -> Option<i64> {
        (!p.is_empty() && p.len() <= max && p.bytes().all(|c| c.is_ascii_digit()))
            .then(|| p.parse().ok())?
    };
    let d: Vec<&str> = date.split('-').collect();
    let t: Vec<&str> = time.split(':').collect();
    let [y, mo, dd] = d[..] else {
        return Err(bad());
    };
    let [h, mi, se] = t[..] else {
        return Err(bad());
    };
    let (y, mo, dd) = (
        part(y, 4).ok_or_else(bad)?,
        part(mo, 2).ok_or_else(bad)?,
        part(dd, 2).ok_or_else(bad)?,
    );
    let (h, mi, se) = (
        part(h, 2).ok_or_else(bad)?,
        part(mi, 2).ok_or_else(bad)?,
        part(se, 2).ok_or_else(bad)?,
    );
    if h > 23 || mi > 59 || se > 61 {
        return Err(bad());
    }
    let day = day_num(&format!("{y:04}-{mo:02}-{dd:02}")).ok_or_else(bad)?;
    Ok(day * 86400 + h * 3600 + mi * 60 + se)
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
    fn local_day_is_a_date() {
        let d = local_day(now());
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
    }

    #[test]
    fn days_count_as_timegm_does() {
        assert_eq!(day_num("1970-01-01"), Some(0));
        assert_eq!(day_num("2000-03-01"), Some(11_017));
        assert_eq!(
            day_num("2026-02-30"),
            day_num("2026-03-02"),
            "a day past its month carries"
        );
        assert_eq!(day_num("2026-13-01"), None);
        assert_eq!(day_num("2026-1-01"), None);
    }

    #[test]
    fn from_utc_iso_reads_what_fromdateiso8601_reads() {
        assert_eq!(from_utc_iso("2026-12-02T16:37:58Z"), Ok(1796229478));
        assert_eq!(from_utc_iso("2026-1-2T6:37:58Z"), Ok(1767335878));
        assert!(from_utc_iso("2026-12-02T16:37:58.5Z").is_err());
        assert!(from_utc_iso("2026-12-02 16:37:58").is_err());
    }
}
