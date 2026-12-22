//! The length of a brief against what the dispatch judge reads of it (ar-11440): fleet-dispatch cuts
//! a row's detail lines to `DISPATCH_DETAIL_CHARS` before the judge sees them, so a brief over it is
//! judged on its first part, often without its `check:` lines. Each verb that writes a brief says so
//! on stderr while its writer can still shorten it; the row is written either way.

use super::*;
use fleet::dispatch_conf::Conf;

/// The tuning key that holds the limit, in fleet-dispatch.conf or a live `dispatch.DETAIL_CHARS`.
const KEY: &str = "DISPATCH_DETAIL_CHARS";

/// Warn of each of `rows`, open rows with their detail lines, that the agent owns and whose brief
/// is over the limit. A row dispatch never picks ([`is_epic_or_story`]) is never judged.
pub(super) fn warn_long(rows: impl IntoIterator<Item = (String, Vec<String>)>) {
    let judged = |(row, details): &(String, Vec<String>)| {
        crate::agent_sheet::owner(row) == Lane::Agent
            && !details.is_empty()
            && !is_epic_or_story(row, details)
    };
    let mut rows = rows.into_iter().filter(judged).peekable();
    // The limit is read once, and only when there is a brief to hold to it.
    let Some(limit) = rows.peek().and_then(|_| limit()) else {
        return;
    };
    for (row, details) in rows {
        // Counted as the judge's cut counts it (fleet `dispatch/candidates.rs`): code points of
        // the lines joined by newlines.
        let len = details.join("\n").chars().count();
        if len > limit {
            eprintln!(
                "warning: the brief is {len} characters and the dispatch judge reads the first {limit} ({KEY}), so shorten it or the rest is not judged: {}",
                md::task_text(&row)
            );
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
