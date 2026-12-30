//! A row's `#at/` gate: when dispatch may start it. The board forms are `#at/<YYYY-MM-DD>/<HHMM>`
//! and `#at/<HHMM>` (today), local time, the forms agent-queue's `gate` reads
//! (the fleet crate's `item_gates` and `hold_for`, src/queue/tags.rs and hold.rs), which is the hold dispatch obeys.
//! This is notes-cli's one reader of them: the board feed's `held_until`, a window's snapshot
//! ([`crate::window`]) and the sweep's soon pin and release cut ([`crate::project_sweep`]).
//! `tests/fixtures/at-gates.tsv` holds both readers to the same answers, and a row writer refuses a
//! tag in neither form ([`refuse_unread`]).

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

/// The `#at/` gates in a row's text before its `<!--` marker, each as written after `#at/`.
pub(crate) fn tags(line: &str) -> impl Iterator<Item = &str> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace()
        .filter_map(|w| w.strip_prefix("#at/"))
}

/// `line` without its `#at/` gates.
pub(crate) fn dropped(line: &str) -> String {
    tags(line).fold(line.to_string(), |l, at| {
        crate::md::drop_tag(&l, &format!("#at/{at}"))
    })
}

/// `HHMM` as a clock time, `None` unless it is four digits, hours under 24 and minutes under 60.
pub(crate) fn hhmm(t: &str) -> Option<NaiveTime> {
    if t.len() != 4 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveTime::from_hms_opt(t[..2].parse().ok()?, t[2..].parse().ok()?, 0)
}

/// When gate `at` (as written after `#at/`) opens: `<YYYY-MM-DD>/<HHMM>` on its date, `<HHMM>` on
/// `today`. None for a gate it cannot read (agent-queue calls that one dead, not dated).
pub(crate) fn opens(at: &str, today: NaiveDate) -> Option<NaiveDateTime> {
    match at.split_once('/') {
        Some((day, time)) => Some(
            NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .ok()?
                .and_time(hhmm(time)?),
        ),
        None => Some(today.and_time(hhmm(at)?)),
    }
}

/// Why gate `at` (as written after `#at/`) is refused where a row is written, or None for one in a
/// form [`opens`] reads. A tag in neither form holds nothing (dispatch would start the row), so the
/// writer names the hour rather than notes guessing one: a date-only `2026-12-31` is told
/// `#at/2026-12-31/HHMM`.
pub(crate) fn refusal(at: &str) -> Option<String> {
    if opens(at, NaiveDate::MIN).is_some() {
        return None;
    }
    let form = "a gate is #at/YYYY-MM-DD/HHMM or #at/HHMM, local time";
    Some(match NaiveDate::parse_from_str(at, "%Y-%m-%d") {
        Ok(_) => format!(
            "#at/{at} names no hour, so no gate reads it and nothing holds the row: write #at/{at}/HHMM ({form})"
        ),
        Err(_) => format!("#at/{at} is not a gate dispatch reads, so nothing holds the row: {form}"),
    })
}

/// Refuse a row write whose `new` text adds an `#at/` tag in neither gate form ([`refusal`]), so
/// nothing is written, the way agent-queue refuses a board form on an item. `old` is the row before
/// the edit, empty for a new row: a tag it already carried is not refused, so a row filed before
/// this check can still be edited, untagged or closed (as `reasons::refuse_bad` does). Every new row
/// (`new_rows`), every row edit (`refuse_row_edit`), `ptask add` before it routes a row and
/// `outbox add` call it.
pub(crate) fn refuse_unread(old: &str, new: &str) -> anyhow::Result<()> {
    let had: Vec<&str> = tags(old).collect();
    match tags(new).filter(|t| !had.contains(t)).find_map(refusal) {
        Some(why) => anyhow::bail!("{why}; nothing was written"),
        None => Ok(()),
    }
}

/// The dated gate of a row, `#at/<YYYY-MM-DD>/<HHMM>`. A plain `#at/<HHMM>` has no date and is
/// `None`.
pub(crate) fn dated(line: &str) -> Option<NaiveDateTime> {
    tags(line)
        .filter(|at| at.contains('/'))
        .find_map(|at| opens(at, NaiveDate::MIN))
}

/// Until when the row's `#at/` gates hold it at `now`: the latest gate still ahead, since dispatch
/// starts it only once every gate has opened. None when none is ahead.
pub(crate) fn held_until(line: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    tags(line)
        .filter_map(|at| opens(at, now.date()))
        .filter(|at| *at > now)
        .max()
}

/// The board feed's `held_until` for row `line` read on `today`: `YYYY-MM-DDTHH:MM` while an open
/// row's gate is ahead, None on a closed row or a clear one.
pub(crate) fn feed_label(line: &str, today: NaiveDate) -> Option<String> {
    if crate::md::is_checked(line) {
        return None;
    }
    held_until(line, feed_clock(today)).map(|t| t.format("%Y-%m-%dT%H:%M").to_string())
}

/// The moment a feed judges a gate against: now when `today` is the clock's day, else the start
/// of `today`, so a feed read for a fixed day (a test, a replay) reads the same every time.
fn feed_clock(today: NaiveDate) -> NaiveDateTime {
    let now = chrono::Local::now().naive_local();
    if now.date() == today {
        now
    } else {
        today.and_time(NaiveTime::MIN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "%Y-%m-%dT%H:%M";

    #[test]
    fn held_until_matches_the_gate_fixture() {
        let rows = include_str!("../../../../tests/fixtures/at-gates.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
        let mut n = 0;
        for l in rows {
            let [tag, now, want] = l.split('\t').collect::<Vec<_>>()[..] else {
                panic!("three columns: {l}")
            };
            let now = NaiveDateTime::parse_from_str(now, STAMP).unwrap();
            let line = format!("- [ ] x #{tag}");
            let got = held_until(&line, now).map(|t| t.format(STAMP).to_string());
            if want == "refused" {
                assert_eq!(got, None, "{l}");
                assert!(refuse_unread("", &line).is_err(), "{l}");
            } else {
                assert_eq!(got.as_deref(), (want != "-").then_some(want), "{l}");
                assert!(refuse_unread("", &line).is_ok(), "{l}");
            }
            n += 1;
        }
        assert!(n >= 6, "the fixture lost its rows");
    }

    #[test]
    fn the_latest_gate_ahead_holds_and_the_marker_is_not_read() {
        let now = NaiveDateTime::parse_from_str("2026-11-30T07:00", STAMP).unwrap();
        let line = "- [ ] x #at/2026-12-01/0200 #at/2026-12-03/0900 <!-- #at/2026-12-09/0900 -->";
        assert_eq!(
            held_until(line, now)
                .map(|t| t.format(STAMP).to_string())
                .as_deref(),
            Some("2026-12-03T09:00")
        );
        assert_eq!(held_until("- [ ] x #at/2599", now), None);
        assert_eq!(held_until("- [ ] x #high", now), None);
        assert_eq!(dated("- [ ] x #at/1300"), None);
        // A date-only tag is refused naming its hour form, and the marker is not read here either.
        let why = refuse_unread("", "- [ ] x #at/2026-12-31")
            .unwrap_err()
            .to_string();
        assert!(why.contains("#at/2026-12-31/HHMM"), "{why}");
        assert!(why.contains("#at/YYYY-MM-DD/HHMM"), "{why}");
        assert!(refuse_unread("", "- [ ] x #at/9am").is_err());
        assert!(refuse_unread("", "- [ ] x #at/0900 <!-- #at/2026-12-31 -->").is_ok());
        // A row that already carried one still takes an edit or a close, not a second bad tag.
        let old = "- [ ] x #at/2026-12-31";
        assert!(refuse_unread(old, "- [x] x #at/2026-12-31").is_ok());
        assert!(refuse_unread(old, "- [ ] x #at/2026-12-31 #at/noon").is_err());
        assert_eq!(
            dated("- [ ] x #at/1300 #at/2026-12-01/0200")
                .map(|t| t.format(STAMP).to_string())
                .as_deref(),
            Some("2026-12-01T02:00")
        );
    }
}
