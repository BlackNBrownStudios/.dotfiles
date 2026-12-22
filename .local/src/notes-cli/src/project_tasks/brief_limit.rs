//! The length of a brief against what the dispatch judge reads of it (ar-11440): fleet-dispatch cuts
//! a row's detail lines to `DISPATCH_DETAIL_CHARS` before the judge sees them, so a brief over it is
//! judged on its first part, often without its `check:` lines. Each verb that writes a brief says so
//! on stderr while its writer can still shorten it; the row is written either way.

use super::*;
use fleet::dispatch_conf::Conf;

/// The tuning key that holds the limit, in fleet-dispatch.conf or a live `dispatch.DETAIL_CHARS`.
const KEY: &str = "DISPATCH_DETAIL_CHARS";

/// Warn when `row`, an open row the agent owns, has a brief (`details`, as
/// [`md::brief_details`] reads it) over the limit. An epic and an item's own story row (an
/// `item:` detail) are never judged.
pub(super) fn warn_long(row: &str, details: &[String]) {
    if crate::agent_sheet::owner(row) != Lane::Agent
        || crate::epics::is_epic(row)
        || details.is_empty()
        || details.iter().any(|d| d.starts_with("item: "))
    {
        return;
    }
    // Counted as the judge's cut counts it (fleet `dispatch/candidates.rs`): code points of the
    // lines joined by newlines.
    let len = details.join("\n").chars().count();
    if let Some(limit) = limit().filter(|&n| len > n) {
        eprintln!(
            "warning: the brief is {len} characters and the dispatch judge reads the first {limit} ({KEY}), so shorten it or the rest is not judged: {}",
            md::task_text(row)
        );
    }
}

/// [`warn_long`] on each open row of a stamped `block`, as a writer puts it on a sheet.
pub(super) fn warn_long_rows(block: &[String]) {
    let text = block.join("\n");
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        if md::is_open_task(l) {
            warn_long(l, &md::brief_details(&lines, i));
        }
    }
}

/// The limit in force. None on a host with no fleet-dispatch.conf (a phone, a worker), which has
/// no limit to read; a conf that is there but does not give one says so.
fn limit() -> Option<usize> {
    if !Conf::path().is_file() {
        return None;
    }
    let read = Conf::load_in(&agent_core::session::home())
        .and_then(|c| c.whole(KEY))
        .and_then(|n| usize::try_from(n).map_err(|_| format!("{KEY} is {n}, below zero")));
    read.map_err(|e| eprintln!("warning: the brief's length was not checked: {e}"))
        .ok()
}
