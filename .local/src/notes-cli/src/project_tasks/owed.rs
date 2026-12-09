//! The rows the board owes, by who wrote them and what they are (ask KTWlyo): a landed epic's
//! verify row and its gaps pass the daily cap, fleet-bench's keyed red passes the evidence gate.

use super::*;
use crate::admission;

/// The origin of a row the board owes a landed epic: fleet-dispatch's verify row of it and the gaps
/// its verify pass finds under it ([`Writer::owed`]). It passes the daily cap and leaves the count
/// (`notes-cap-verify`; ask KTWlyo: a verify only checks merged work).
pub(crate) const ORIGIN_VERIFY: &str = "verify";

/// The origin of fleet-bench's red: its keyed row of a failing check at a reason of normal or
/// above ([`Writer::owed`]). It passes the evidence gate (`notes-gate-red`; ask KTWlyo: a normal
/// red kept as an improvement had no owner) and the daily cap holds it like any row.
pub(crate) const ORIGIN_RED: &str = "red";

/// The origins notes stamps on a row the board owes, by who wrote it and what it is, never by a
/// name the writer gives: [`super::inbox_followup`] writes them as it writes
/// [`super::CARRIED_ORIGINS`].
pub(super) const OWED_ORIGINS: [&str; 2] = [ORIGIN_VERIFY, ORIGIN_RED];

/// The runner whose pass queues a landed epic's verify (`AGENTCTL_NAME=fleet-dispatch`,
/// reconcile_epics): the one writer whose verify row the gate admits ([`owed_admits`]).
pub(super) const EPIC_VERIFIER: &str = "fleet-dispatch";

/// The runner whose keyed rows are reds (`AGENTCTL_NAME=fleet-bench`, fleet-triage's board_upsert).
const RED_FILER: &str = "fleet-bench";

impl Writer {
    /// Whether `row` is fleet-dispatch's verify row of a landed epic, from that runner's own shell.
    pub(super) fn verify_row(&self, row: &str) -> bool {
        self.runner && self.name.as_deref() == Some(EPIC_VERIFIER) && crate::gate::verify_check(row)
    }

    /// The origin the board owes `row` by ([`OWED_ORIGINS`]), else None: [`ORIGIN_VERIFY`] for
    /// fleet-dispatch's verify row of a landed epic and for a gap its verify item files under that
    /// epic, [`ORIGIN_RED`] for fleet-bench's keyed red at a reason of normal or above. A writer
    /// `notes outbox file` rebuilt from a line's `#origin/` carries it as its name, and keeps it
    /// only for a row that is what it claims ([`owes`]). Only an agent row is owed, so a row on
    /// `lane` Human reads nothing.
    pub(super) fn owed(&self, p: &Profile, lane: Lane, row: &str) -> Option<&'static str> {
        if lane != Lane::Agent {
            return None;
        }
        let from = self.from.as_deref();
        if let Some(o) = OWED_ORIGINS
            .into_iter()
            .find(|o| self.name.as_deref() == Some(*o))
        {
            return owes(p, o, from, row).then_some(o);
        }
        let gap = from.is_some_and(|f| crate::gate::verify_tie(p, f, row));
        if self.verify_row(row) || gap {
            Some(ORIGIN_VERIFY)
        } else if self.runner
            && self.key.is_some()
            && self.name.as_deref() == Some(RED_FILER)
            && crate::gate::red_reason(row)
        {
            Some(ORIGIN_RED)
        } else {
            None
        }
    }
}

/// The origin of `row`, filed from the outbox line `line`: the one notes stamped on it
/// ([`super::carried_origin`]), an owed one only while `row` is what it claims ([`owes`]: triage
/// may file the line as other rows, `--as`), else [`ORIGIN_VERIFY`] for a gap its `#from/` verify
/// item files under its epic (a line written before the stamp, or one typed into an inbox).
pub(crate) fn line_origin(p: &Profile, line: &str, row: &str) -> Option<&'static str> {
    let from = origin_item(line);
    match carried_origin(line) {
        Some(o) if OWED_ORIGINS.contains(&o) => owes(p, o, from.as_deref(), row).then_some(o),
        Some(o) => Some(o),
        None => from
            .is_some_and(|f| crate::gate::verify_tie(p, &f, row))
            .then_some(ORIGIN_VERIFY),
    }
}

/// Whether `row`, from item `from`, is what owed origin `o` claims, whoever stamped it: a verify
/// row of the epic it sits under or a gap tied to `from`'s epic ([`ORIGIN_VERIFY`]), a row whose
/// own `#why/` is a red's ([`ORIGIN_RED`]). The gate and the cap read the stamp only through it.
fn owes(p: &Profile, o: &str, from: Option<&str>, row: &str) -> bool {
    match o {
        ORIGIN_VERIFY => {
            crate::gate::verify_check(row)
                || from.is_some_and(|f| crate::gate::verify_tie(p, f, row))
        }
        ORIGIN_RED => crate::gate::red_reason(row),
        _ => false,
    }
}

/// Whether the evidence gate admits `row` by its owed origin, on either door: fleet-dispatch's
/// verify row of the epic it sits under (`notes-gate-verify-check`; only that runner's own shell
/// gets [`ORIGIN_VERIFY`] for it, so neither a session nor the row's title can claim it) and
/// fleet-bench's keyed red (`notes-gate-red`).
pub(super) fn owed_admits(owed: Option<&str>, row: &str) -> bool {
    match owed {
        Some(ORIGIN_VERIFY) => {
            admission::exempt(admission::GATE_VERIFY_CHECK) && crate::gate::verify_check(row)
        }
        Some(ORIGIN_RED) => admission::exempt(admission::GATE_RED),
        _ => false,
    }
}

/// The valve's verdict on `row`: a verify row passes the daily cap and leaves its count
/// (`notes-cap-verify`, [`crate::gate::owed_refusal`]), a paused board still holds it; any other
/// row meets the cap ([`crate::gate::cap_refusal`]).
pub(super) fn owed_or_cap(
    p: &Profile,
    canon: &str,
    row: &str,
    want: Option<&str>,
    pending: usize,
    owed: Option<&str>,
) -> Result<Option<String>> {
    if owed == Some(ORIGIN_VERIFY) && admission::exempt(admission::CAP_VERIFY) {
        return crate::gate::owed_refusal(p, canon, row, pending);
    }
    crate::gate::cap_refusal(p, canon, row, want, pending)
}
