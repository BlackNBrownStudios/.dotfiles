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
    fn mktime(tm: *mut Tm) -> i64;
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

/// `date -u +%Y-%m-%dT%H:%M:%SZ` for `t` (fmt.sh `now_utc`): the stamp the admission log keeps and
/// compares as a string.
pub fn utc_z(t: i64) -> String {
    format!("{}Z", &utc_iso(t)[..19])
}

/// `date +%F` for `t`, in the local zone: the day a done item is filed under.
pub fn local_day(t: i64) -> String {
    let tm = broken_down(t, true);
    format!("{:04}-{:02}-{:02}", tm.year + 1900, tm.mon + 1, tm.mday)
}

/// `date +%Y-%m-%dT%H:%M:%S%z` for `t`, in the local zone: `2026-12-08T18:38:57-0800`, the stamp
/// fmt.sh `now_iso` writes into an ask.
pub fn local_iso(t: i64) -> String {
    let tm = broken_down(t, true);
    let off = tm.gmtoff;
    let (sign, off) = if off < 0 { ('-', -off) } else { ('+', off) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}{:02}",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec,
        off / 3600,
        off % 3600 / 60
    )
}

/// `printf '%(%Y-%m-%dT%H:%M)T'` for `t`, in the local zone: the minute the hold tags compare against.
pub fn local_minute(t: i64) -> String {
    let tm = broken_down(t, true);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min
    )
}

/// The numbers of `s` in order, split on any other character: `2026-12-08T17:05` is 2026 12 8 17 5.
fn numbers(s: &str) -> Vec<i64> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// Seconds since the epoch of the local time `YYYY-MM-DD[T ]HH:MM[:SS]`, as `date -d` reads it; `None`
/// for any other shape.
pub fn local_epoch(stamp: &str) -> Option<i64> {
    let n = numbers(stamp);
    if !(5..=6).contains(&n.len()) || stamp.len() < 16 {
        return None;
    }
    let mut tm = broken_down(0, false);
    tm.year = (n[0] - 1900) as i32;
    tm.mon = (n[1] - 1) as i32;
    tm.mday = n[2] as i32;
    tm.hour = n[3] as i32;
    tm.min = n[4] as i32;
    tm.sec = n.get(5).copied().unwrap_or(0) as i32;
    tm.isdst = -1;
    // SAFETY: mktime only reads and normalises the struct we own.
    let t = unsafe { mktime(&mut tm) };
    (t != -1).then_some(t)
}

/// Days from 1970-01-01 to the civil date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds since the epoch of an ISO time a queue header holds (`started:`): `YYYY-MM-DDTHH:MM:SS`
/// then `Z`, `+HH:MM` or `+HHMM` (UTC and an offset), or nothing (local time, as `date -d` reads it).
pub fn iso_epoch(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 || !s.is_char_boundary(19) {
        return None;
    }
    let (when, zone) = s.split_at(19);
    let n = numbers(when);
    if n.len() != 6 || when.as_bytes()[10] != b'T' && when.as_bytes()[10] != b' ' {
        return None;
    }
    let off = match zone {
        "" => return local_epoch(when),
        "Z" => 0,
        z => {
            let sign = match z.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = z[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let v: i64 = digits.parse().ok()?;
            sign * ((v / 100) * 3600 + (v % 100) * 60)
        }
    };
    let days = days_from_civil(n[0], n[1], n[2]);
    Some(days * 86_400 + n[3] * 3600 + n[4] * 60 + n[5] - off)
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
    fn iso_epoch_reads_utc_and_offsets() {
        assert_eq!(iso_epoch("2024-12-07T21:00:05Z"), Some(1_733_605_205));
        assert_eq!(iso_epoch("2024-12-07T13:00:05-08:00"), Some(1_733_605_205));
        assert_eq!(iso_epoch("2024-12-07T22:00:05+0100"), Some(1_733_605_205));
        assert_eq!(iso_epoch("not a time"), None);
        assert_eq!(iso_epoch("2024-12-07T21:00:05 junk"), None);
    }

    #[test]
    fn a_local_minute_reads_back_as_its_epoch() {
        let t = 1_733_605_200; // a whole minute
        assert_eq!(local_epoch(&local_minute(t)), Some(t));
        assert_eq!(iso_epoch(&format!("{}:00", local_minute(t))), Some(t));
        assert_eq!(local_epoch("12:30"), None);
    }

    #[test]
    fn local_day_is_a_date() {
        let d = local_day(now());
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
    }

    #[test]
    fn local_iso_reads_back_as_the_same_second() {
        for t in [0, 1_733_605_205, now()] {
            let s = local_iso(t);
            assert_eq!(s.len(), 24, "{s}");
            assert_eq!(iso_epoch(&s), Some(t), "{s}");
        }
    }
}
