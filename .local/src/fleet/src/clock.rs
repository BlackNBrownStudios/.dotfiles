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

/// jq's `strflocaltime("%Y-%m-%dT%H:%M:%S%z")` for `t`: `2026-12-07T13:00:05-0800`.
pub fn local_iso(t: i64) -> String {
    let tm = broken_down(t, true);
    #[allow(clippy::unnecessary_cast)] // c_long is i32 on 32-bit targets
    let off = tm.gmtoff as i64;
    let (sign, a) = if off < 0 { ('-', -off) } else { ('+', off) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}{:02}",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec,
        a / 3600,
        a % 3600 / 60
    )
}

/// Days since 1970-01-01 of year `y`, month `m` (1 to 12), day `d`, by Howard Hinnant's
/// days_from_civil; a day past its month's end carries into the next, as timegm does.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// C's isspace in the C locale; a NUL ends a C string.
fn c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// glibc strptime's get_number at `s[*i..]`: spaces skipped, then up to `n` digits, read while
/// ten times the value so far stays within `hi`; `None` outside `lo..=hi`.
fn field(s: &[u8], i: &mut usize, lo: i64, hi: i64, n: u32) -> Option<i64> {
    while s.get(*i).copied().is_some_and(c_space) {
        *i += 1;
    }
    let digit = |i: usize| {
        s.get(i)
            .filter(|c| c.is_ascii_digit())
            .map(|c| i64::from(c - b'0'))
    };
    let mut v = digit(*i)?;
    *i += 1;
    for _ in 1..n {
        match digit(*i).filter(|_| v * 10 <= hi) {
            Some(d) => {
                v = v * 10 + d;
                *i += 1;
            }
            None => break,
        }
    }
    (lo..=hi).contains(&v).then_some(v)
}

/// jq's `ep` on a string (fleet-bench's JQ_LIB, a queue or gh time): the first `.digits` cut, then
/// `fromdate`. `None` where that fails.
pub fn iso_epoch(s: &str) -> Option<i64> {
    let mut b = s.as_bytes().to_vec();
    let dot = (0..b.len()).find(|&i| b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit));
    if let Some(i) = dot {
        let end = (i + 1..b.len())
            .find(|&j| !b[j].is_ascii_digit())
            .unwrap_or(b.len());
        b.drain(i..end);
    }
    from_iso(&b)
}

/// jq's `fromdateiso8601`: glibc's strptime of `%Y-%m-%dT%H:%M:%SZ` (each field may be short or
/// space-led, the rest of the text empty or led by a space) and timegm. `None` where that fails
/// (a fraction of a second too), and for the second before the epoch, the -1 jq's mktime refuses.
pub fn fromdate(s: &str) -> Option<i64> {
    from_iso(s.as_bytes())
}

fn from_iso(b: &[u8]) -> Option<i64> {
    let mut i = 0;
    let lit = |i: &mut usize, c: u8| (b.get(*i) == Some(&c)).then(|| *i += 1);
    let y = field(b, &mut i, 0, 9999, 4)?;
    lit(&mut i, b'-')?;
    let m = field(b, &mut i, 1, 12, 2)?;
    lit(&mut i, b'-')?;
    let d = field(b, &mut i, 1, 31, 2)?;
    lit(&mut i, b'T')?;
    let h = field(b, &mut i, 0, 23, 2)?;
    lit(&mut i, b':')?;
    let mi = field(b, &mut i, 0, 59, 2)?;
    lit(&mut i, b':')?;
    let sec = field(b, &mut i, 0, 61, 2)?;
    lit(&mut i, b'Z')?;
    if b.get(i).is_some_and(|&c| c != 0 && !c_space(c)) {
        return None;
    }
    let t = days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + sec;
    (t != -1).then_some(t)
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
    fn local_iso_is_a_time_with_an_offset() {
        let s = local_iso(now());
        assert_eq!(s.len(), 24, "{s}");
        assert!(matches!(&s[19..20], "+" | "-"), "{s}");
    }

    #[test]
    fn iso_epoch_reads_what_jq_ep_reads() {
        for (s, want) in [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2026-12-08T14:52:07Z", Some(1_796_741_527)),
            ("2026-12-08T14:52:07.123Z", Some(1_796_741_527)),
            ("2026-1-8T1:2:3Z", Some(1_767_834_123)),
            (" 2026-12-08T14:52:07Z x", Some(1_796_741_527)),
            ("2026-02-31T00:00:00Z", Some(1_772_496_000)),
            ("2026-04-4T00:00:00Z", Some(1_775_260_800)),
            ("2026-04-40T00:00:00Z", None),
            ("1969-12-31T23:59:59Z", None),
            ("+2026-12-08T14:52:07Z", None),
            ("20260-12-08T14:52:07Z", None),
            ("2026-12-08T14:52:07z", None),
            ("2026-12-08T14:52:07+00:00", None),
            ("2026-12-08T14:52:07 Z", None),
            ("2026-12-08T14:52:07Zx", None),
            ("2026-12-08T14:52:07.5.5Z", None),
            ("", None),
        ] {
            assert_eq!(iso_epoch(s), want, "{s:?}");
        }
    }

    #[test]
    fn fromdate_refuses_a_fraction_jq_ep_cuts() {
        assert_eq!(fromdate("2026-12-08T14:52:07Z "), Some(1_796_741_527));
        assert_eq!(fromdate("2026-12-08T14:52:07.123Z"), None);
        assert_eq!(fromdate("2026-12-08T14:52:07"), None);
    }
}
