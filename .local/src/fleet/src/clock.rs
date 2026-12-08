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

/// Epoch seconds of a stamp `YYYY-MM-DDTHH:MM:SS`, an optional fraction, then `Z`, `+HHMM` or
/// `+HH:MM` (`local_iso`, `utc_iso` and `date -Is` all write one). Anything else is None.
pub fn stamp_epoch(s: &str) -> Option<i64> {
    let (civil, rest) = (s.get(..19)?, s.get(19..)?);
    let rest = match rest.strip_prefix('.') {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    let off = match rest {
        "Z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let hm = rest[1..].replacen(':', "", 1);
            if hm.len() != 4 || !hm.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            sign * (hm[..2].parse::<i64>().ok()? * 3600 + hm[2..].parse::<i64>().ok()? * 60)
        }
    };
    let utc = agent_core::transcript::iso_epoch(&format!("{civil}Z"))?;
    Some(utc as i64 - off)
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
    fn local_iso_reads_back_as_the_same_second() {
        for t in [0, 1_733_605_205, now()] {
            let s = local_iso(t);
            assert_eq!(s.len(), 24, "{s}");
            assert_eq!(stamp_epoch(&s), Some(t), "{s}");
        }
    }

    #[test]
    fn stamp_epoch_takes_each_zone_form_and_nothing_else() {
        let t = 1_733_605_205;
        for s in [
            "2024-12-07T21:00:05Z",
            "2024-12-07T21:00:05+00:00",
            "2024-12-07T13:00:05-0800",
            "2024-12-07T13:00:05-08:00",
            "2024-12-08T02:30:05+0530",
            "2024-12-07T21:00:05.360Z",
        ] {
            assert_eq!(stamp_epoch(s), Some(t), "{s}");
        }
        for s in [
            "",
            "2024-12-07T21:00:05",
            "2024-12-07 21:00:05Z",
            "2024-12-07T21:00:05+8",
            "soon",
        ] {
            assert_eq!(stamp_epoch(s), None, "{s}");
        }
    }
}
