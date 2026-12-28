//! The length of a brief against what the dispatch judge reads of it (ar-11440): fleet-dispatch cuts
//! a row's detail lines to `DISPATCH_DETAIL_CHARS` before the judge sees them, so a brief over it is
//! judged on its first part, often without its `check:` lines. Each verb that writes a brief says so
//! on stderr while its writer can still shorten it; the row is written either way.

use super::*;
use fleet::dispatch_constants::DISPATCH_DETAIL_CHARS;

/// Warn of each of `rows`, open rows with their detail lines, that the agent owns and whose brief
/// is over the limit. A row dispatch never picks ([`is_epic_or_story`]) is never judged.
pub(super) fn warn_long(rows: impl IntoIterator<Item = (String, Vec<String>)>) {
    let judged = |(row, details): &(String, Vec<String>)| {
        crate::agent_sheet::owner(row) == Lane::Agent
            && !details.is_empty()
            && !is_epic_or_story(row, details)
    };
    for (row, details) in rows.into_iter().filter(judged) {
        // Counted as the judge's cut counts it (fleet `dispatch/candidates.rs`): code points of
        // the lines joined by newlines.
        let len = details.join("\n").chars().count();
        if len > DISPATCH_DETAIL_CHARS {
            eprintln!(
                "warning: the brief is {len} characters and the dispatch judge reads the first {DISPATCH_DETAIL_CHARS} (DISPATCH_DETAIL_CHARS), so shorten it or the rest is not judged: {}",
                md::task_text(&row)
            );
        }
    }
}
