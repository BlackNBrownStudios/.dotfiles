//! Wall-clock strings the bash tools wrote with `date`, from libc's own calendar (gmtime_r,
//! localtime_r), so the calendar needs no dependency and reads TZ as `date` does.

pub const DAY: i64 = 86_400; // mechanism: seconds in a day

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

unsafe extern "C" {
    fn gmtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    fn mktime(tm: *mut Tm) -> i64;
}

/// Whole seconds since the epoch, now: agent-core's one clock.
pub use agent_core::now;

/// The time since the epoch, zero on a clock before 1970: the one raw system-clock read of the fleet crates, so the sub-second
/// readers (a run id, a scratch name, a timestamp with nanoseconds) and the whole-second ones share it.
pub fn since_epoch() -> std::time::Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}

/// The epoch in nanoseconds: a run id or a scratch name that two calls in one second must not share.
pub fn nanos() -> u128 {
    since_epoch().as_nanos()
}

/// jq's `now`: seconds since the epoch with their fraction, for a port of a jq that compares against it.
pub fn now_f64() -> f64 {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(t) = crate::test_util::calls::tick() {
        return t as f64;
    }
    since_epoch().as_secs_f64()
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

/// `%Y-%m-%dT%H:%M:%S` for `t`, in the local zone or UTC: the one layout every stamp below cuts.
fn iso(t: i64, local: bool) -> String {
    let tm = broken_down(t, local);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec
    )
}

/// `date -u -Is` for `t`: `2026-12-07T21:00:05+00:00`. UTC, so lines from every host and either
/// side of a DST change compare as strings.
pub fn utc_iso(t: i64) -> String {
    format!("{}+00:00", iso(t, false))
}

/// `date -u +%Y-%m-%dT%H:%M:%SZ` for `t` (fmt.sh `now_utc`): the stamp the admission log keeps and
/// compares as a string.
pub fn utc_z(t: i64) -> String {
    format!("{}Z", iso(t, false))
}

/// `date +%F` for `t`, in the local zone: the day a done item is filed under.
pub fn local_day(t: i64) -> String {
    iso(t, true)[..10].to_string()
}

/// `date +%F` now, in the local zone.
pub fn today() -> String {
    local_day(now())
}

/// `printf '%(%Y-%m-%dT%H:%M)T'` for `t`, in the local zone: the minute the hold tags compare against.
pub fn local_minute(t: i64) -> String {
    iso(t, true)[..16].to_string()
}

/// `date -d @t '+%F %T %Z'`: local, with the zone's abbreviation (`PST`), as boot-cause records a death.
pub fn local_zoned(t: i64) -> String {
    let tm = broken_down(t, true);
    let zone = if tm.zone.is_null() {
        String::new()
    } else {
        // SAFETY: localtime_r points zone at a NUL-terminated name in libc's static tzname storage.
        unsafe { std::ffi::CStr::from_ptr(tm.zone) }
            .to_string_lossy()
            .into_owned()
    };
    format!("{} {zone}", iso(t, true).replace('T', " "))
}

/// `date +%Y%m%d-%H%M%S` for `t`, in the local zone: the stamp an item's file name opens with.
pub fn local_stamp(t: i64) -> String {
    iso(t, true).replace(['-', ':'], "").replace('T', "-")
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
    let sec = n.get(5).copied().unwrap_or(0);
    civil_epoch([n[0], n[1], n[2]], [n[3], n[4], sec])
}

/// Seconds since the epoch of a local year, month and day at an hour, minute and second: mktime's, so a day
/// past either end of its month carries, and a 23 or 25 hour day is counted as it is.
fn civil_epoch([y, m, d]: [i64; 3], [hour, min, sec]: [i64; 3]) -> Option<i64> {
    let mut tm = broken_down(0, false);
    tm.year = (y - 1900) as i32;
    tm.mon = (m - 1) as i32;
    tm.mday = d as i32;
    tm.hour = hour as i32;
    tm.min = min as i32;
    tm.sec = sec as i32;
    tm.isdst = -1;
    // SAFETY: mktime only reads and normalises the struct we own.
    let t = unsafe { mktime(&mut tm) };
    (t != -1).then_some(t)
}

/// The local year, month and day of `t`.
fn local_ymd(t: i64) -> [i64; 3] {
    let tm = broken_down(t, true);
    [tm.year + 1900, tm.mon + 1, tm.mday].map(i64::from)
}

/// The local midnight that ends the day of `t`.
pub fn next_midnight(t: i64) -> Option<i64> {
    let [y, m, d] = local_ymd(t);
    civil_epoch([y, m, d + 1], [0; 3])
}

/// POSIX `[[:space:]]` in the C locale (C's isspace): space, tab, newline, vertical tab, form feed, carriage return.
pub fn c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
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
    let days = agent_core::days_from_civil(n[0], n[1], n[2]);
    Some(days * 86_400 + n[3] * 3600 + n[4] * 60 + n[5] - off)
}

/// Epoch seconds of a stamp `YYYY-MM-DDTHH:MM:SS`, an optional fraction, then `Z`, `+HHMM` or
/// `+HH:MM` (`local_iso`, `utc_iso` and `date -Is` all write one): `iso_epoch` that wants a zone and
/// takes a fraction. Anything else is None.
pub fn stamp_epoch(s: &str) -> Option<i64> {
    let (civil, rest) = (s.get(..19)?, s.get(19..)?);
    let rest = match rest.strip_prefix('.') {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    if rest.is_empty() || civil.as_bytes()[10] != b'T' {
        return None;
    }
    iso_epoch(&format!("{civil}{rest}"))
}

/// Seconds since the epoch of a time a stamp, a flag or a person gives: the one reader of any of these forms.
/// Those of `date -d` the fleet uses, a time with no zone being local:
/// - `@N`: the epoch itself;
/// - `YYYY-MM-DD`, alone (its midnight) or with a clock after a `T` or a space;
/// - `now`, `today`, `yesterday` or `tomorrow`, alone (this moment, a day back or on) or with a clock;
/// - a weekday in any case, three letters or more of its name, alone (its midnight) or with a clock: today when
///   today is that day, else the next one;
/// - a clock alone, today's: `HH:MM[:SS[.digits]]`, then `Z`, `UTC`, `+HH`, `+HHMM` or `+HH:MM`, or no zone;
/// - `[+-]N <unit> [ago]`, a unit of `sec`, `second`, `min`, `minute`, `hour`, `day` (24 hours) or `week`, or
///   its plural.
///
/// `None` for anything else, a day its month does not have included.
pub fn epoch_of(s: &str) -> Option<i64> {
    epoch_from(s.trim(), now())
}

fn epoch_from(s: &str, now: i64) -> Option<i64> {
    if let Some(n) = s.strip_prefix('@') {
        return n.parse().ok();
    }
    if let Some(day) = s.get(..10).filter(|d| day_shape(d)) {
        if !utc_z(day_num(day)? * 86_400).starts_with(day) {
            return None;
        }
        let ymd = numbers(day).try_into().ok()?;
        return match &s[10..] {
            "" => civil_epoch(ymd, [0; 3]),
            at => clock_on(ymd, at.strip_prefix(['T', ' '])?),
        };
    }
    let (word, clock) = s.split_once(' ').unwrap_or((s, ""));
    if let Some(on) = days_to_weekday(word, now) {
        let [y, m, d] = local_ymd(now);
        return match clock {
            "" => civil_epoch([y, m, d + on], [0; 3]),
            clock => clock_on([y, m, d + on], clock),
        };
    }
    let days = match word {
        "now" | "today" => 0,
        "yesterday" => -1,
        "tomorrow" => 1,
        _ => return span(s).map_or_else(|| clock_on(local_ymd(now), s), |n| now.checked_add(n)),
    };
    if clock.is_empty() {
        return Some(now + days * 86_400);
    }
    let [y, m, d] = local_ymd(now);
    clock_on([y, m, d + days], clock)
}

/// Seconds since the epoch of `HH:MM[:SS[.digits]][ zone]` on a day.
fn clock_on([y, m, d]: [i64; 3], s: &str) -> Option<i64> {
    let s = s.trim_start();
    let end = s
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, ':' | '.'))
        .unwrap_or(s.len());
    let (clock, zone) = s.split_at(end);
    let whole = match clock.split_once('.') {
        Some((whole, part)) if !part.is_empty() && !part.contains([':', '.']) => whole,
        Some(_) => return None,
        None => clock,
    };
    let mut hms = [0; 3];
    let parts: Vec<&str> = whole.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    for (n, part) in hms.iter_mut().zip(parts) {
        *n = part.parse().ok().filter(|_| part.len() == 2)?;
    }
    let [hour, min, sec] = hms;
    if hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    match zone.trim_start() {
        "" => civil_epoch([y, m, d], hms),
        zone => Some(
            agent_core::days_from_civil(y, m, d) * 86_400 + hour * 3600 + min * 60 + sec
                - zone_secs(zone)?,
        ),
    }
}

/// The seconds east of UTC of a zone: `Z`, `UTC`, `+HH`, `+HHMM` or `+HH:MM`.
fn zone_secs(zone: &str) -> Option<i64> {
    if matches!(zone, "Z" | "UTC") {
        return Some(0);
    }
    let (sign, digits) = match zone.strip_prefix('-') {
        Some(d) => (-1, d),
        None => (1, zone.strip_prefix('+')?),
    };
    let digits = digits.replacen(':', "", 1);
    if !matches!(digits.len(), 2 | 4) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: i64 = digits[..2].parse().ok()?;
    let min: i64 = digits.get(2..4).map_or(Some(0), |m| m.parse().ok())?;
    (hour < 24 && min < 60).then_some(sign * (hour * 3600 + min * 60))
}

/// The days from `now`'s local day to the weekday `word` names, 0 when it is that day.
fn days_to_weekday(word: &str, now: i64) -> Option<i64> {
    const DAYS: [&str; 7] = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];
    let word = word.to_ascii_lowercase();
    let day = DAYS
        .iter()
        .position(|d| word.len() >= 3 && d.starts_with(&word))?;
    Some((day as i64 - i64::from(broken_down(now, true).wday)).rem_euclid(7))
}

/// The seconds of `[+-]N <unit> [ago]`, below 0 for a time gone.
fn span(s: &str) -> Option<i64> {
    let (s, sign) = s.strip_suffix(" ago").map_or((s, 1), |s| (s, -1));
    let (n, unit) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic())?);
    let secs = match unit.strip_suffix('s').unwrap_or(unit) {
        "sec" | "second" => 1,
        "min" | "minute" => 60,
        "hour" => 3600,
        "day" => 86_400,
        "week" => 7 * 86_400,
        _ => return None,
    };
    n.trim_end().parse::<i64>().ok()?.checked_mul(sign * secs)
}

/// jq's `strflocaltime("%Y-%m-%dT%H:%M:%S%z")` for `t`: `2026-12-07T13:00:05-0800`, also the stamp
/// fmt.sh `now_iso` writes into an ask.
pub fn local_iso(t: i64) -> String {
    format!("{}{}", iso(t, true), offset(t, ""))
}

/// `date -Is` for `t`: `2026-12-07T13:00:05-08:00`, the stamp the shepherd ledger writes.
pub fn local_is(t: i64) -> String {
    format!("{}{}", iso(t, true), offset(t, ":"))
}

/// The local zone's offset from UTC at `t`, in seconds east: jq's `(t | localtime | mktime) - t`.
pub fn gmtoff(t: i64) -> i64 {
    #[allow(clippy::unnecessary_cast)] // c_long is i32 on 32-bit targets
    let off = broken_down(t, true).gmtoff as i64;
    off
}

/// The local zone's offset at `t`, `+HHMM`, its hours and minutes split by `sep`.
pub fn offset(t: i64, sep: &str) -> String {
    let off = gmtoff(t);
    let (sign, a) = if off < 0 { ('-', -off) } else { ('+', off) };
    format!("{sign}{:02}{sep}{:02}", a / 3600, a % 3600 / 60)
}

/// `%a` in English, for `local_hm` and `local_day_hm`.
fn weekday(wday: i32) -> &'static str {
    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    NAMES.get(wday as usize).copied().unwrap_or("?")
}

/// jq's `strflocaltime("%a %H:%M")` for `t` with English day names, as the C and en_US locales the
/// fleet runs in print them (jq follows LC_TIME): `Mon 13:00`.
pub fn local_hm(t: i64) -> String {
    let tm = broken_down(t, true);
    let day = weekday(tm.wday);
    format!("{day} {:02}:{:02}", tm.hour, tm.min)
}

/// `date +%H:%M` for `t`, in the local zone: `13:00`.
pub fn local_clock(t: i64) -> String {
    let tm = broken_down(t, true);
    format!("{:02}:{:02}", tm.hour, tm.min)
}

/// `date +%H:%M:%S` for `t`, in the local zone: `13:00:05`.
pub fn local_clock_s(t: i64) -> String {
    iso(t, true)[11..19].to_string()
}

/// `date -d @t '+%a %b %-d %H:%M'` in the local zone, English names as `local_hm`: `Mon Dec 7 13:00`.
pub fn local_day_hm(t: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let tm = broken_down(t, true);
    let day = weekday(tm.wday);
    let mon = MONTHS.get(tm.mon as usize).copied().unwrap_or("?");
    format!("{day} {mon} {} {:02}:{:02}", tm.mday, tm.hour, tm.min)
}

/// `date -d @t '+%a %d %H:%M'` in the local zone, English names as `local_hm`: `Mon 07 13:00`.
pub fn local_wd_hm(t: i64) -> String {
    let tm = broken_down(t, true);
    let day = weekday(tm.wday);
    format!("{day} {:02} {:02}:{:02}", tm.mday, tm.hour, tm.min)
}

/// `date -d @t '+%m-%d %H:%M'` (and jq's `strflocaltime("%m-%d %H:%M")`) in the local zone.
pub fn local_md_hm(t: i64) -> String {
    let tm = broken_down(t, true);
    format!(
        "{:02}-{:02} {:02}:{:02}",
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min
    )
}

/// `s` is shaped `YYYY-MM-DD` (bash's `^[0-9]{4}-[0-9]{2}-[0-9]{2}$`), its digits unchecked.
pub fn day_shape(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Today's local date as a day number.
pub fn today_num() -> i64 {
    day_num(&local_day(now())).unwrap_or_default()
}

/// The `YYYY-MM-DD` of a day number.
pub fn day_of(n: i64) -> String {
    utc_z(n * 86400)[..10].to_string()
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` (strptime's `%Y-%m-%d`, then timegm, which carries a
/// day past its month into the next).
pub fn day_num(s: &str) -> Option<i64> {
    if !day_shape(s) {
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
    Some(agent_core::days_from_civil(y, m, dd))
}

/// jq's `fromdateiso8601` as UTC seconds: glibc strptime of `%Y-%m-%dT%H:%M:%SZ`, where each
/// number may follow whitespace and takes 1 to 2 digits (4 for the year), and what follows the `Z`
/// must be nothing or start with whitespace; anything else fails, and so do 1969-12-31T23:59:58Z
/// and 23:59:59Z, which jq reads as timegm's -1 and -2 errors.
pub fn from_utc_iso(s: &str) -> Result<i64, String> {
    let bad = || format!("date \"{s}\" does not match format \"%Y-%m-%dT%H:%M:%SZ\"");
    let b = s.as_bytes();
    let mut at = 0;
    let mut num = |max: usize, lo: i64, hi: i64, then: u8| -> Option<i64> {
        while b.get(at).copied().is_some_and(c_space) {
            at += 1;
        }
        let start = at;
        while at - start < max && b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        let n: i64 = s.get(start..at)?.parse().ok()?;
        (b.get(at) == Some(&then) && (lo..=hi).contains(&n)).then(|| {
            at += 1;
            n
        })
    };
    let mut field = |max, lo, hi, then| num(max, lo, hi, then).ok_or_else(bad);
    let y = field(4, 0, 9999, b'-')?;
    let mo = field(2, 1, 12, b'-')?;
    let dd = field(2, 1, 31, b'T')?;
    let h = field(2, 0, 23, b':')?;
    let mi = field(2, 0, 59, b':')?;
    let se = field(2, 0, 61, b'Z')?;
    let rest = s.get(at..).unwrap_or("");
    if !(rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '\x0b')) {
        return Err(bad());
    }
    let day = day_num(&format!("{y:04}-{mo:02}-{dd:02}")).ok_or_else(bad)?;
    // jq reads timegm's -1 and -2 as its own failures
    match day * 86400 + h * 3600 + mi * 60 + se {
        -1 => Err("invalid gmtime representation".into()),
        -2 => Err("mktime not supported on this platform".into()),
        t => Ok(t),
    }
}

/// jq's `ep` on a string (fleet-bench's JQ_LIB, a queue or gh time): the first `.digits` cut, then
/// `fromdateiso8601`. `None` where that fails, and for the two seconds before the epoch.
pub fn jq_epoch(s: &str) -> Option<i64> {
    let mut b = s.as_bytes().to_vec();
    let dot = (0..b.len()).find(|&i| b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit));
    if let Some(i) = dot {
        let end = (i + 1..b.len())
            .find(|&j| !b[j].is_ascii_digit())
            .unwrap_or(b.len());
        b.drain(i..end);
    }
    from_utc_iso(&String::from_utf8_lossy(&b)).ok()
}

/// fmt.sh JQ_EPOCH's `epoch` on a string: `fromdateiso8601` of its first 19 characters and a `Z`,
/// less the first `+hh:mm` or `-hhmm` offset after them; `None` for "" or a head that does not
/// parse. jq_epoch cuts a `.digits`, which `epoch` does not, so a head holding one is `None`.
pub fn epoch(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    let head: String = s.chars().take(19).chain(['Z']).collect();
    let b = head.as_bytes();
    if b.windows(2).any(|w| w[0] == b'.' && w[1].is_ascii_digit()) {
        return None;
    }
    let rest: Vec<char> = s.chars().skip(19).collect();
    Some(jq_epoch(&head)? - iso_offset(&rest))
}

/// `capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")` on `r`, as seconds east; 0 with no match.
fn iso_offset(r: &[char]) -> i64 {
    let dig = |i: usize| r.get(i).and_then(|c| c.to_digit(10)).map(i64::from);
    let two = |i: usize| Some(dig(i)? * 10 + dig(i + 1)?);
    for (i, c) in r.iter().enumerate() {
        let sign = match c {
            '+' => 1,
            '-' => -1,
            _ => continue,
        };
        let Some(h) = two(i + 1) else { continue };
        let m = (r.get(i + 3) == Some(&':'))
            .then(|| two(i + 4))
            .flatten()
            .or_else(|| two(i + 3));
        if let Some(m) = m {
            return sign * (h * 3600 + m * 60);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_reads_an_offset_as_jq_epoch_does() {
        for (s, want) in [
            ("2026-12-08T14:52:07Z", Some(1_796_741_527)),
            ("2026-12-08T14:52:07+00:00", Some(1_796_741_527)),
            ("2026-12-08T06:52:07-08:00", Some(1_796_741_527)),
            ("2026-12-08T06:52:07-0800", Some(1_796_741_527)),
            ("2026-12-08T06:52:07.123-08:00", Some(1_796_741_527)),
            ("2026-12-08T14:52:07", Some(1_796_741_527)),
            ("2026-12-08", None),
            ("", None),
            ("nope", None),
        ] {
            assert_eq!(epoch(s), want, "{s:?}");
        }
    }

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
    fn local_stamp_is_the_local_minute_and_second_without_separators() {
        let t = 1_733_605_205;
        let (st, min) = (local_stamp(t), local_minute(t));
        assert_eq!(st.len(), 15, "{st}");
        assert_eq!(&st[..13], min.replace(['-', ':'], "").replace('T', "-"));
        assert_eq!(&st[13..], "05", "{st}");
    }

    #[test]
    fn local_iso_reads_back_as_the_same_second() {
        for t in [0, 1_733_605_205, now()] {
            let s = local_iso(t);
            assert_eq!(s.len(), 24, "{s}");
            assert_eq!(iso_epoch(&s), Some(t), "{s}");
            let is = local_is(t);
            assert_eq!(is.len(), 25, "{is}");
            assert_eq!(&is[22..23], ":", "{is}");
            assert_eq!(iso_epoch(&is), Some(t), "{is}");
        }
    }

    #[test]
    fn local_iso_and_hm_carry_the_local_offset_and_day() {
        let t = 1_733_605_205;
        let iso = local_iso(t);
        assert_eq!(iso.len(), 24, "{iso}");
        assert!(matches!(&iso[19..20], "+" | "-"), "{iso}");
        assert_eq!(&iso[11..16], &local_hm(t)[4..], "the hour and minute agree");
        assert!(
            ["Fri ", "Sat ", "Sun "].contains(&&local_hm(t)[..4]),
            "2024-12-07 is a Saturday in UTC, a day either side in any zone"
        );
    }

    #[test]
    fn local_hm_names_the_weekday_and_the_minute() {
        // seven noons in a row name the seven weekdays in order, in any zone
        let days: Vec<String> = (0..7)
            .map(|d| local_hm(1_796_731_200 + d * 86_400))
            .collect();
        let names: Vec<&str> = days.iter().map(|s| &s[..3]).collect();
        let at = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
            .iter()
            .position(|d| *d == names[0])
            .unwrap();
        for (k, n) in names.iter().enumerate() {
            assert_eq!(
                *n,
                ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][(at + k) % 7]
            );
        }
        assert!(days
            .iter()
            .all(|s| s.len() == 9 && &s[3..4] == " " && &s[6..7] == ":"));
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
        // strptime skips blanks before a number, and jq allows a blank after the Z
        assert_eq!(from_utc_iso(" 2026-12-02T 16:37:58Z\n"), Ok(1796229478));
        assert_eq!(from_utc_iso("2026-12-02T16:37:58Z x"), Ok(1796229478));
        assert!(from_utc_iso("2026-12-02T16:37:58Zjunk").is_err());
        assert!(from_utc_iso("02026-12-02T16:37:58Z").is_err());
        assert!(from_utc_iso("2026-12-02T16:37:62Z").is_err());
        assert_eq!(from_utc_iso("1970-01-01T00:00:00Z"), Ok(0));
        assert_eq!(from_utc_iso("1960-01-01T00:00:00Z"), Ok(-315_619_200));
        assert!(from_utc_iso("1969-12-31T23:59:59Z").is_err());
        assert!(from_utc_iso("1969-12-31T23:59:58Z").is_err());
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

    #[test]
    fn epoch_of_reads_a_stamp_in_each_zone_form() {
        let t = 1_733_605_205;
        for s in [
            "@1733605205",
            "2024-12-07T21:00:05Z",
            " 2024-12-07 21:00:05 UTC\n",
            "2024-12-07T21:00:05.360Z",
            "2024-12-07T13:00:05-0800",
            "2024-12-07 13:00:05 -08:00",
            "2024-12-07T13:00:05-08",
            "2024-12-08T02:30:05+05:30",
        ] {
            assert_eq!(epoch_of(s), Some(t), "{s}");
        }
        assert_eq!(epoch_of("2024-12-07T21:00Z"), Some(t - 5));
    }

    #[test]
    fn epoch_of_reads_local_days_clocks_and_spans() {
        let now = 1_733_605_205;
        let day = local_day(now);
        let midnight = local_epoch(&format!("{day}T00:00"));
        assert!(midnight.is_some());
        let at = |s: &str| epoch_from(s, now);
        assert_eq!(at(&day), midnight);
        assert_eq!(at(&local_minute(now)), Some(now - 5));
        assert_eq!(at(&local_clock(now)), Some(now - 5));
        assert_eq!(at(&format!("today {}", local_clock(now))), Some(now - 5));
        assert_eq!(at("tomorrow 00:00"), next_midnight(now));
        assert_eq!(at("yesterday 00:00").and_then(next_midnight), midnight);
        for (s, off) in [
            ("now", 0),
            ("yesterday", -86_400),
            ("tomorrow", 86_400),
            ("-1 hour", -3600),
            ("90 min ago", -5400),
            ("2 weeks ago", -14 * 86_400),
            ("+3 days", 3 * 86_400),
            ("30sec", 30),
        ] {
            assert_eq!(at(s), Some(now + off), "{s}");
        }
    }

    #[test]
    fn epoch_of_reads_a_weekday_as_today_or_the_next_one() {
        let now = 1_733_605_205;
        for on in 0..7 {
            let t = now + on * 86_400;
            let (name, day) = (weekday(broken_down(t, true).wday), local_day(t));
            let at = |clock: &str| local_epoch(&format!("{day}T{clock}"));
            assert_eq!(epoch_from(name, now), at("00:00"), "{name}");
            let late = format!("{} 22:00", name.to_lowercase());
            assert_eq!(epoch_from(&late, now), at("22:00"), "{late}");
        }
        for (short, full) in [("tues", "Tuesday"), ("THU", "thursday")] {
            assert_eq!(epoch_from(short, now), epoch_from(full, now), "{short}");
        }
    }

    #[test]
    fn epoch_of_refuses_what_is_no_time() {
        for s in [
            "tu 22:00",
            "month",
            "tue noon",
            "Tue Dec 7 13:00",
            "",
            "@",
            "@soon",
            "no such day",
            "yesterday noon",
            "2026-02-30",
            "2026-13-01T00:00:00Z",
            "2026-01-01T25:00:00Z",
            "2026-01-01T00:00:00+24:00",
            "2026-01-01T00:00:00 junk",
            "2026-01-01T00:00:00.x",
            "2026-01-0100:00",
            "12:3",
            "12",
            "3 fortnights",
            "days",
            "9223372036854775807 weeks",
            "9223372036854775807 sec",
        ] {
            assert_eq!(epoch_of(s), None, "{s:?}");
        }
    }

    #[test]
    fn next_midnight_ends_the_day_of_its_time() {
        let t = 1_733_605_205;
        let next = next_midnight(t).unwrap();
        assert!(next > t && next <= t + 86_400);
        assert_eq!(local_clock(next), "00:00");
        assert_eq!(local_day(next - 1), local_day(t));
        // the last day of a year carries into the next, in any zone
        let eve = local_epoch("2024-12-31T12:00").unwrap();
        assert_eq!(local_day(next_midnight(eve).unwrap()), "2025-01-01");
    }

    #[test]
    fn jq_epoch_reads_what_jq_ep_reads() {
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
            ("1969-12-31T23:59:58Z", None),
            ("+2026-12-08T14:52:07Z", None),
            ("20260-12-08T14:52:07Z", None),
            ("2026-12-08T14:52:07z", None),
            ("2026-12-08T14:52:07+00:00", None),
            ("2026-12-08T14:52:07 Z", None),
            ("2026-12-08T14:52:07Zx", None),
            ("2026-12-08T14:52:07.5.5Z", None),
            ("", None),
        ] {
            assert_eq!(jq_epoch(s), want, "{s:?}");
        }
    }
}
