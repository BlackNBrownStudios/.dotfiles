//! Reading the record back: the events of a day, a span or a filter, and the lines that do not read.

use super::*;
use std::fs;

/// Every event on `day` (`YYYY-MM-DD`), oldest first. A line that does not parse is skipped.
/// `ts` is serialized first, so a line from another day is passed over without parsing it:
/// `notes today` reads this on every shell start. Only tests read it whole.
#[cfg(test)]
pub fn on_day(p: &Profile, day: &str) -> Vec<Event> {
    read_day(p, day).0
}

pub(super) fn read_day(p: &Profile, day: &str) -> (Vec<Event>, Vec<Reject>) {
    let head = format!("{{\"ts\":\"{day}");
    read(p, |l| l.starts_with(&head))
}

/// Every event the record holds, oldest first.
pub fn all(p: &Profile) -> Vec<Event> {
    read(p, |_| true).0
}

/// The events whose record line `keep` takes, oldest first: a cheap read of the whole record for
/// one kind of event.
pub fn matching(p: &Profile, keep: impl Fn(&str) -> bool) -> Vec<Event> {
    read(p, keep).0
}

pub(super) fn read_since(p: &Profile, days: i64) -> (Vec<Event>, Vec<Reject>) {
    let cut = (chrono::Local::now() - chrono::Duration::days(days - 1))
        .format("%Y-%m-%d")
        .to_string();
    read(p, |l| l.get(7..17).is_some_and(|d| d >= &cut[..]))
}

/// A line of the record that does not read as an event (a torn write), as `notes log --json`
/// prints it so comms-lint counts it: dated by the event before it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Reject {
    pub ts: String,
    pub text: String,
    pub reject: &'static str,
}

/// The record's bytes: none when there is no record; any other failure is the error.
pub(super) fn record_bytes(p: &Profile) -> std::io::Result<Vec<u8>> {
    match fs::read(path(p)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        r => r,
    }
}

/// Each line of `bytes`, `Err` holding a line that is not UTF-8, so one bad byte costs its line
/// and not the record.
pub(super) fn record_lines(
    bytes: &[u8],
) -> impl Iterator<Item = Result<&str, std::borrow::Cow<'_, str>>> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| std::str::from_utf8(l).map_err(|_| String::from_utf8_lossy(l)))
}

/// The record's lines that `keep` picks, as events, and the ones that do not read.
pub(super) fn read(p: &Profile, keep: impl Fn(&str) -> bool) -> (Vec<Event>, Vec<Reject>) {
    let (mut events, mut rejects) = (vec![], vec![]);
    // A record that does not read is one reject `notes log` shows, and a line on stderr for the
    // callers that keep only events: silence would read as a quiet record.
    let bytes = record_bytes(p).unwrap_or_else(|e| {
        let text = format!("{}: {e}", path(p).display());
        eprintln!("notes: the record does not read: {text}");
        rejects.push(Reject {
            ts: String::new(),
            text,
            reject: "a record that does not read",
        });
        vec![]
    });
    for line in record_lines(&bytes) {
        let (l, reject) = match &line {
            Ok(l) => (*l, "a record line that does not read as an event"),
            Err(l) => (l.as_ref(), "a record line that is not UTF-8"),
        };
        if !keep(l) {
            continue;
        }
        // A line made UTF-8 by replacement is no event even when it parses as one.
        match serde_json::from_str::<Event>(l) {
            Ok(e) if line.is_ok() => events.push(e),
            _ => rejects.push(Reject {
                ts: events
                    .last()
                    .map(|e: &Event| e.ts.clone())
                    .unwrap_or_default(),
                text: l.to_string(),
                reject,
            }),
        }
    }
    // Oldest first by instant, whatever order the lines came in: an imported worker event is
    // appended after newer local ones.
    events.sort_by_key(|e| chrono::DateTime::parse_from_rfc3339(&e.ts).ok());
    (events, rejects)
}
