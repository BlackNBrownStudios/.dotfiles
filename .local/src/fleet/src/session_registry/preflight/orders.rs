//! The fleet orders that hold for a while ("we have 12 hours until the reset"), shown to every
//! session that starts, resumes or compacts. They are the `- until <time> | <text>` lines of the
//! shepherd's orders.md; a line with no `until` is policy for the fleet lead's pass alone.

use super::Ctx;

const SHOWN: usize = 5; // mechanism: the newest shown, to fit the preflight's byte BUDGET
const CHARS: usize = 300; // mechanism: one order's text, to fit the same BUDGET; a cut one says so

/// The orders in force with a trailing blank line, or nothing when there is none.
pub(super) fn block(c: &Ctx) -> String {
    let text = std::fs::read_to_string(&c.orders).unwrap_or_default();
    let live: Vec<String> = text.lines().filter_map(|l| line(l, c.now)).collect();
    if live.is_empty() {
        return String::new();
    }
    let mut out = format!("Fleet orders in force now ({}):\n", c.orders.display());
    for l in live.iter().rev().take(SHOWN) {
        out.push_str(&format!("  {l}\n"));
    }
    if live.len() > SHOWN {
        out.push_str(&format!("  +{} older\n", live.len() - SHOWN));
    }
    out.push('\n');
    out
}

/// One line as a session reads it; None for one that has ended or carries no `until`. An end that is
/// no full date and time is shown and says so, since dropping it would lose the human's word unseen.
fn line(l: &str, now: i64) -> Option<String> {
    let rest = l.trim().strip_prefix("- until ")?;
    let (until, text) = rest.split_once('|').unwrap_or(("", rest));
    let (until, text) = (until.trim(), cut(text.trim()));
    match end_of(until) {
        Some(end) if end <= now => None,
        Some(_) => Some(format!("until {until}: {text}")),
        None => Some(format!("(unreadable end time '{until}') {text}")),
    }
}

/// The end of a `YYYY-MM-DD HH:MM`, alone of the forms `epoch_of` reads: `12 hours` or `20:00` is
/// read against the clock of each session start, so an order ending then would never end.
fn end_of(until: &str) -> Option<i64> {
    let (day, clock) = (until.get(..10)?, until.get(10..)?);
    if !crate::clock::day_shape(day) || clock.is_empty() {
        return None;
    }
    crate::clock::epoch_of(until)
}

/// The text whole up to [`CHARS`], else cut with a mark, so no lost "do not" reads as complete.
fn cut(text: &str) -> String {
    if text.chars().count() <= CHARS {
        return text.into();
    }
    let head: String = text.chars().take(CHARS).collect();
    format!("{head}... (cut: read the rest in the file)")
}
