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

/// jq's `strflocaltime("%Y-%m-%dT%H:%M:%S%z")` for `t`: `2026-10-27T00:21:51-0700`.
pub fn local_iso(t: i64) -> String {
    let tm = broken_down(t, true);
    let off = tm.gmtoff as i64;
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

/// Days since 1970-01-01 of a civil date (Howard Hinnant's days_from_civil). A day past its
/// month carries into the next, as timegm carries it.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// jq's `fromdateiso8601`: glibc strptime of `%Y-%m-%dT%H:%M:%SZ` (each number after any
/// whitespace, at most its width of digits and inside its range; trailing whitespace allowed, as
/// jq allows it), then timegm. `None` where jq fails.
pub fn from_iso8601(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let mut i = 0;
    let space = |c: u8| c == b' ' || (b'\t'..=b'\r').contains(&c);
    // glibc's get_number: digits while under the width and the value can still grow inside `to`
    let num = |i: &mut usize, from: i64, to: i64, width: usize| -> Option<i64> {
        while b.get(*i).copied().is_some_and(space) {
            *i += 1;
        }
        let (mut v, mut n) = (0i64, 0);
        while let Some(c) = b.get(*i).filter(|c| c.is_ascii_digit()) {
            if n == width || (n > 0 && v * 10 > to) {
                break;
            }
            v = v * 10 + i64::from(c - b'0');
            n += 1;
            *i += 1;
        }
        (n > 0 && (from..=to).contains(&v)).then_some(v)
    };
    let lit = |i: &mut usize, c: u8| (b.get(*i) == Some(&c)).then(|| *i += 1);
    let y = num(&mut i, 0, 9999, 4)?;
    lit(&mut i, b'-')?;
    let mo = num(&mut i, 1, 12, 2)?;
    lit(&mut i, b'-')?;
    let d = num(&mut i, 1, 31, 2)?;
    lit(&mut i, b'T')?;
    let h = num(&mut i, 0, 23, 2)?;
    lit(&mut i, b':')?;
    let mi = num(&mut i, 0, 59, 2)?;
    lit(&mut i, b':')?;
    let sec = num(&mut i, 0, 61, 2)?;
    lit(&mut i, b'Z')?;
    b[i..].first().is_none_or(|&c| space(c)).then_some(())?;
    let t = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec;
    // jq reads timegm's -1 and -2 as its own failures ("invalid gmtime representation", "mktime not supported")
    (t != -1 && t != -2).then_some(t)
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
    fn from_iso8601_reads_what_jq_reads() {
        for (s, want) in [
            ("2026-12-08T10:00:00Z", Some(1_796_724_000)),
            ("2026-1-8T10:00:00Z", Some(1_767_866_400)),
            ("2026-12-08T1:2:3Z", Some(1_796_691_723)),
            (" 2026-12-08T10:00:00Z", Some(1_796_724_000)),
            ("2026-12-08T10:00:00Z ", Some(1_796_724_000)),
            ("2026-12-08T10:00:00Z x", Some(1_796_724_000)),
            ("2026-02-30T10:00:60Z", Some(1_772_445_660)),
            ("1970-01-01T00:00:00Z", Some(0)),
            ("1960-01-01T00:00:00Z", Some(-315_619_200)),
            ("1969-12-31T23:59:59Z", None),
            ("1969-12-31T23:59:58Z", None),
            ("2026-12-08T10:00:00+00:00", None),
            ("2026-12-08T10:00:00.5Z", None),
            ("2026-12-08T10:00:00Zx", None),
            ("02026-12-08T10:00:00Z", None),
            ("2026-123-08T10:00:00Z", None),
            ("2026-12-08T24:00:00Z", None),
            ("", None),
        ] {
            assert_eq!(from_iso8601(s), want, "{s:?}");
        }
    }

    #[test]
    fn local_iso_carries_the_zone_offset() {
        let t = 1_733_605_205;
        let s = local_iso(t);
        assert_eq!(s.len(), 24, "{s}");
        let off = broken_down(t, true).gmtoff as i64;
        let sign = if off < 0 { "-" } else { "+" };
        let z = format!("{sign}{:02}{:02}", off.abs() / 3600, off.abs() % 3600 / 60);
        assert!(s.ends_with(&z), "{s} {z}");
        let utc = from_iso8601(&format!("{}Z", &s[..19])).unwrap();
        assert_eq!(utc - off, t, "{s}");
    }

    #[test]
    fn local_day_is_a_date() {
        let d = local_day(now());
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
    }
}
