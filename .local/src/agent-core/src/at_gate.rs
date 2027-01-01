//! A row's `#at/` gate: when dispatch may start it. The board forms are `#at/<YYYY-MM-DD>/<HHMM>` and
//! `#at/<HHMM>` (today), local time; a closed item from before ar-12177, a PR body's hold and a
//! plan's `(at ...)` spell the time `<YYYY-MM-DD>T<HH:MM>` or `<HH:MM>`. [`At`] is the one reader of both: the queue's hold, which dispatch obeys, the gate verb,
//! a plan line, the board feed's `held_until`, a window's snapshot and the sweep's release cut all take
//! a gate's time from it, so the label cannot drift from the hold. `tests/fixtures/at-gates.tsv` pins its
//! answers, and a row writer refuses a tag in neither form ([`refuse_unread`]).

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

/// The time a gate names: a clock time, and the date it is on when the gate names one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    day: Option<NaiveDate>,
    time: NaiveTime,
}

impl At {
    /// A gate as written after `at/`: `<YYYY-MM-DD>/<HHMM>` or `<HHMM>`, every digit written and the
    /// date one its month has. None for anything else, which never opens.
    pub fn board(v: &str) -> Option<At> {
        let (day, time) = match v.split_once('/') {
            Some((d, t)) => (Some(day(d)?), t),
            None => (None, v),
        };
        let time = clock(time.get(..2)?, time.get(2..)?)?;
        Some(At { day, time })
    }

    /// A gate as written after `at:`: `<YYYY-MM-DD>T<HH:MM>` or `<HH:MM>`.
    pub fn colon(v: &str) -> Option<At> {
        let (day, time) = match v.split_once('T') {
            Some((d, t)) => (Some(day(d)?), t),
            None => (None, v),
        };
        let (h, m) = time.split_once(':')?;
        Some(At {
            day,
            time: clock(h, m)?,
        })
    }

    /// The gate a whole tag is, `at/...` or `at:...`, with no `#`.
    pub fn tag(t: &str) -> Option<At> {
        match t.strip_prefix("at/") {
            Some(v) => At::board(v),
            None => At::colon(t.strip_prefix("at:")?),
        }
    }

    /// Whether it names its date; one that does not is read on the day asked about.
    pub fn dated(&self) -> bool {
        self.day.is_some()
    }

    /// When it opens, a clock time on `today`.
    pub fn opens(&self, today: NaiveDate) -> NaiveDateTime {
        self.day.unwrap_or(today).and_time(self.time)
    }

    /// When it opens as the local minute `YYYY-MM-DDTHH:MM`, a clock time on `today` (`YYYY-MM-DD`):
    /// two of them compare as text in the order they open.
    pub fn minute(&self, today: &str) -> String {
        match self.day {
            Some(_) => self.colon_form(),
            None => format!("{today}T{}", self.colon_form()),
        }
    }

    /// Its value after `at/`, as the board writes it.
    pub fn board_form(&self) -> String {
        let time = self.time.format("%H%M");
        match self.day {
            Some(d) => format!("{d}/{time}"),
            None => time.to_string(),
        }
    }

    /// Its value after `at:`, as a closed older item and a PR body have it.
    pub fn colon_form(&self) -> String {
        let time = self.time.format("%H:%M");
        match self.day {
            Some(d) => format!("{d}T{time}"),
            None => time.to_string(),
        }
    }
}

/// `s` as `n` ASCII digits.
fn number(s: &str, n: usize) -> Option<u32> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

/// Two digits of an hour and two of a minute, 00:00 to 23:59.
fn clock(h: &str, m: &str) -> Option<NaiveTime> {
    NaiveTime::from_hms_opt(number(h, 2)?, number(m, 2)?, 0)
}

/// `YYYY-MM-DD`, zero-padded, a date its month has.
fn day(s: &str) -> Option<NaiveDate> {
    let mut p = s.splitn(3, '-');
    let y = number(p.next()?, 4)?;
    let (m, d) = (number(p.next()?, 2)?, number(p.next()?, 2)?);
    NaiveDate::from_ymd_opt(y as i32, m, d)
}

/// Whether `v` (as written after `at/`) is a date with no hour, the mistake a refusal names the fix for.
pub fn no_hour(v: &str) -> bool {
    day(v).is_some()
}

/// The `#at/` gates in a row's text before its `<!--` marker, each as written after `#at/`.
pub fn tags(line: &str) -> impl Iterator<Item = &str> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    head.split_whitespace()
        .filter_map(|w| w.strip_prefix("#at/"))
}

/// `line` without its `#at/` gates.
pub fn dropped(line: &str) -> String {
    tags(line).fold(line.to_string(), |l, at| {
        crate::md::drop_tag(&l, &format!("#at/{at}"))
    })
}

/// When gate `at` (as written after `#at/`) opens, a clock one on `today`; None for one never read.
pub fn opens(at: &str, today: NaiveDate) -> Option<NaiveDateTime> {
    At::board(at).map(|a| a.opens(today))
}

/// Why gate `at` (as written after `#at/`) never opens, or None for one in a form [`At::board`] reads.
/// The gate verb calls such a row dead and a row writer refuses the tag, each naming the hour form
/// rather than guessing an hour: a date-only `#at/2026-12-23` once read as no gate, and its row started
/// a week early (ar-10069).
pub fn refusal(at: &str) -> Option<String> {
    if At::board(at).is_some() {
        return None;
    }
    let form = "a gate is #at/YYYY-MM-DD/HHMM or #at/HHMM, local time";
    Some(if no_hour(at) {
        format!("#at/{at} names no hour, so it never opens: write #at/{at}/HHMM ({form})")
    } else {
        format!("#at/{at} is in neither gate form, so it never opens: {form}")
    })
}

/// Refuse a row write whose `new` text adds an `#at/` tag in neither gate form ([`refusal`]), so
/// nothing is written, the way agent-queue refuses a board form on an item. `old` is the row before
/// the edit, empty for a new row: a tag it already carried is not refused, so a row filed before
/// this check can still be edited, untagged or closed (as `reasons::refuse_bad` does). Every new row
/// (`new_rows`), every row edit (`refuse_row_edit`), `ptask add` before it routes a row and
/// `outbox add` call it.
pub fn refuse_unread(old: &str, new: &str) -> anyhow::Result<()> {
    let had: Vec<&str> = tags(old).collect();
    match tags(new).filter(|t| !had.contains(t)).find_map(refusal) {
        Some(why) => anyhow::bail!("{why}; nothing was written"),
        None => Ok(()),
    }
}

/// The dated gate of a row, `#at/<YYYY-MM-DD>/<HHMM>`. A plain `#at/<HHMM>` has no date and is
/// `None`.
pub fn dated(line: &str) -> Option<NaiveDateTime> {
    tags(line)
        .filter(|at| at.contains('/'))
        .find_map(|at| opens(at, NaiveDate::MIN))
}

/// Until when the row's `#at/` gates hold it at `now`: the latest gate still ahead, since dispatch
/// starts it only once every gate has opened. None when none is ahead.
pub fn held_until(line: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    tags(line)
        .filter_map(|at| opens(at, now.date()))
        .filter(|at| *at > now)
        .max()
}

/// The board feed's `held_until` for row `line` read on `today`: `YYYY-MM-DDTHH:MM` while an open
/// row's gate is ahead, None on a closed row or a clear one.
pub fn feed_label(line: &str, today: NaiveDate) -> Option<String> {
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
    fn a_gate_reads_the_same_in_both_spellings_and_writes_back_as_given() {
        for (board, colon) in [
            ("at/0930", "at:09:30"),
            ("at/2027-01-21/0000", "at:2027-01-21T00:00"),
            ("at/2028-02-29/2359", "at:2028-02-29T23:59"),
        ] {
            let at = At::tag(board).expect(board);
            assert_eq!(At::tag(colon), Some(at), "{colon}");
            assert_eq!(format!("at/{}", at.board_form()), board);
            assert_eq!(format!("at:{}", at.colon_form()), colon);
        }
        let day = "2027-01-20";
        let minute = |t| At::tag(t).map(|a| a.minute(day));
        assert_eq!(minute("at/0930").as_deref(), Some("2027-01-20T09:30"));
        assert_eq!(
            minute("at/2027-01-21/0930").as_deref(),
            Some("2027-01-21T09:30")
        );
    }

    // Each of these was a time to one of the readers this replaced and no time to another.
    #[test]
    fn a_time_no_clock_or_calendar_has_is_no_gate_in_either_spelling() {
        for t in [
            "at/2599",
            "at/0960",
            "at/2400",
            "at/2026-02-31/0900",
            "at/2027-02-29/0900",
            "at/2027-1-5/0900",
            "at/2026-12-31",
            "at/2026-12-31/",
            "at/2026-12-31/0900/x",
            "at/+900",
            "at/090",
            "at/09000",
            "at/09:00",
            "at/2026-12-31T09:00",
            "at/",
            "at/\u{e9}\u{e9}",
            "at:2026-02-31T09:00",
            "at:2027-1-5T09:00",
            "at:2026-12-31",
            "at:2026-12-31/0900",
            "at:25:99",
            "at:9:00",
            "at:0900",
            "at:",
            "0900",
            "after/ar-1",
        ] {
            assert_eq!(At::tag(t), None, "{t}");
        }
        assert!(no_hour("2026-12-31"));
        for v in ["2026-02-31", "2027-1-5", "2026-12-31/0900", "0900", ""] {
            assert!(!no_hour(v), "{v}");
        }
    }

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
