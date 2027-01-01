//! How triage's follow-up door (`filing::followup_refusal`) judges one row of a session's line: the
//! intake kind check first, then the evidence gate.

use super::*;

/// The refusal of `row`, filed from the session line `line` of item `from` onto the board at
/// `dest` (`canon` its name), before any pass lifts it (`gate::pass_admits`). CI, test, build,
/// deploy or marketing work, in the row or in the line, is refused whatever reason it gives:
/// health work (`health`) lifts it no more than a critical `#why/`. Triage's blocker of a row its
/// item was returned on passes the kind check: refusing it leaves that row gated on a follow-up
/// that never files (ar-9162).
pub(super) fn followup_row_refusal(
    dest: &Path,
    canon: &str,
    line: &str,
    row: &str,
    from: Option<&str>,
    want: Option<&str>,
    health: bool,
) -> Result<Option<String>> {
    let kind = (!blocks_returned_row(dest, row, from))
        .then(|| {
            crate::gate::kind_refusal(canon, row, want)
                .or_else(|| crate::gate::kind_refusal(canon, line, want))
        })
        .flatten();
    Ok(match kind {
        Some(why) => Some(why),
        None => crate::gate::refusal(canon, row, want)?.filter(|_| !health),
    })
}

/// The row is triage's blocker row (`#why/blocks-work`, route.rs `blocker_row`) of an open row on
/// the board that waits on the line's item (`#outbox/<item>`).
fn blocks_returned_row(dest: &Path, row: &str, from: Option<&str>) -> bool {
    let Some(from) = from else {
        return false;
    };
    let gate = format!("outbox/{}", from.to_lowercase());
    md::find_hashtags(row)
        .iter()
        .any(|t| t == "why/blocks-work")
        && task_sheet(dest)
            .and_then(|s| fs::read_to_string(s).ok())
            .is_some_and(|c| {
                c.lines()
                    .any(|l| md::is_open_task(l) && md::find_hashtags(l).contains(&gate))
            })
}
