//! The fleet orders that hold for a while ("we have 12 hours until the reset"), shown to every
//! session that starts, resumes or compacts. They are the `- until <time> | <text>` lines of the
//! shepherd's orders.md; a line with no `until` is policy for the fleet lead's pass alone.

use super::holds::cut_reason;
use super::Ctx;

const SHOWN: usize = 5; // limit(size): the newest orders shown; the preflight has one byte budget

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

/// One line as a session reads it; None for one that has ended or carries no `until`. An end no
/// date reads is shown and says so, since dropping it would lose the human's word unseen.
fn line(l: &str, now: i64) -> Option<String> {
    let rest = l.trim().strip_prefix("- until ")?;
    let (until, text) = rest.split_once('|').unwrap_or(("", rest));
    let (until, text) = (until.trim(), cut_reason(text.trim()));
    match crate::clock::epoch_of(until) {
        Some(end) if end <= now => None,
        Some(_) => Some(format!("until {until}: {text}")),
        None => Some(format!("(unreadable end time) {text}")),
    }
}
