//! The text of a stored moment: RFC 3339 in local time with the offset only, as every line of
//! `events.jsonl` and every `started_at` in `state.json` has it. jiff alone would write UTC for a
//! [`Timestamp`], or add the zone name in brackets for a local time. `#[serde(with)]` uses this.

use jiff::{tz::TimeZone, Timestamp};
use serde::{de::Error, Deserialize, Deserializer, Serializer};

/// `ts` as local time in `tz`: no fraction, or 3, 6 or 9 digits of it, then `-08:00`, or `Z` at a
/// zero offset.
pub(crate) fn text(ts: Timestamp, tz: TimeZone) -> String {
    let local = ts.to_zoned_datetime(tz);
    let fraction = match local.subsec_nanosecond() {
        0 => "",
        n if n % 1_000_000 == 0 => "%.3f",
        n if n % 1_000 == 0 => "%.6f",
        _ => "%.9f",
    };
    let offset = if local.offset().is_zero() { "Z" } else { "%:z" };
    local
        .strftime(&format!("%Y-%m-%dT%H:%M:%S{fraction}{offset}"))
        .to_string()
}

pub(crate) fn serialize<S: Serializer>(ts: &Timestamp, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&text(*ts, TimeZone::system()))
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Timestamp, D::Error> {
    String::deserialize(d)?.parse().map_err(D::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each text is the form the chrono build wrote, and comes back unchanged.
    #[test]
    fn keeps_the_stored_text() {
        // Los Angeles by rule, so the test needs no zone files.
        let la = TimeZone::posix("PST8PDT,M3.2.0,M11.1.0").unwrap();
        for (stored, tz) in [
            ("2026-12-30T23:04:22.474685361-08:00", &la),
            ("2026-07-13T12:17:29.204435-07:00", &la),
            ("2026-07-13T12:17:29.200-07:00", &la),
            ("2026-07-13T12:17:29-07:00", &la),
            // The hour that happens twice when DST ends, each side of the change.
            ("2026-11-01T01:30:00-07:00", &la),
            ("2026-11-01T01:30:00-08:00", &la),
            ("2026-12-31T07:04:22.474685361Z", &TimeZone::UTC),
        ] {
            assert_eq!(text(stored.parse().unwrap(), tz.clone()), stored);
        }
    }
}
