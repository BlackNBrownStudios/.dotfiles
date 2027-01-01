//! The intake kind check at the filing doors (`gate::kind_refusal`, then the evidence gate): a
//! writer's own row ([`self_filed_refusal`]) and one row of a session's line triage files
//! ([`followup_row_refusal`]), with the runners whose rows skip it.

use super::*;

/// The runner that files the one row for a test red on several branches at once
/// (`AGENTCTL_NAME=shepherd`, its conf's NAME; fleet `shepherd/shared.rs`): the one writer whose
/// CI or test row the gate admits ([`Writer::files_shared_red`]).
pub(in crate::project_tasks) const SHARED_RED_FILER: &str = "shepherd";

impl Writer {
    /// Whether `row` is shepherd's one row for a test red on several branches at once
    /// ([`crate::gate::shared_red`]), which the gate and its kind check admit: only from that
    /// runner's own shell ([`SHARED_RED_FILER`]), so no session can claim it by its title.
    pub(in crate::project_tasks) fn files_shared_red(&self, row: &str) -> bool {
        self.runner
            && self.name.as_deref() == Some(SHARED_RED_FILER)
            && admission::exempt(admission::GATE_SHARED_RED)
            && crate::gate::shared_red(row)
    }

    /// Whether a session, queue item or runner writes: what the human sheet's door holds.
    pub(crate) fn is_automated(&self) -> bool {
        self.automated
    }
}

/// The refusal of a row `writer` files itself while triage is off: the kind check first, then the
/// evidence gate; a plan phase's pass and a verify gap lift both. Dispatch's verify row and
/// shepherd's shared-red row are their runners' alone and skip both.
pub(super) fn self_filed_refusal(
    p: &Profile,
    canon: &str,
    row: &str,
    want: Option<&str>,
    writer: &Writer,
) -> Result<Option<String>> {
    if !writer.gated() || writer.verifies_epic(row) || writer.files_shared_red(row) {
        return Ok(None);
    }
    let why = match crate::gate::kind_refusal(canon, row, want) {
        Some(why) => Some(why),
        None => crate::gate::refusal(canon, row, want)?,
    };
    Ok(why.filter(|_| !crate::gate::pass_admits(p, writer.from.as_deref(), row)))
}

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
