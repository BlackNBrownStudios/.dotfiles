//! Whether inbox-triage reads the outbox, and the writers that file their own row while it is off
//! (ar-7321): with `agentctl enabled inbox-triage` exiting 1 nothing files an outbox line, so a
//! writer whose row would wait there files it on its board under triage's own checks.

use super::*;

/// A keyed filer triage files for proposes its key once, on the outbox path and while it files
/// its own row: an open outbox line, or a triage drop within the window, under the key holds the
/// add, and the filer still takes exit 4 ([`proposed_earlier`]).
pub(super) fn keyed_earlier(
    p: &Profile,
    writer: &Writer,
    name: &str,
    text: &str,
) -> Result<Option<i32>> {
    let Some(k) = writer.key.as_deref().filter(|_| writer.triages()) else {
        return Ok(None);
    };
    if !proposed_earlier(p, name, k)? {
        return Ok(None);
    }
    println!("inboxed earlier: {text}");
    Ok(Some(EXIT_INBOXED))
}

/// The origin an outbox line's row records when the line names no writer (`#agent` alone).
pub(crate) const OUTBOX_ORIGIN: &str = "outbox";

/// Whether inbox-triage reads the outbox: `Probe` asks its switch once a process (only when a row
/// would wait there), and a test names the answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Triage {
    Probe,
    On,
    Off,
}

impl Triage {
    fn on(self) -> bool {
        match self {
            Triage::Probe => !crate::stages::triage_off(),
            Triage::On => true,
            Triage::Off => false,
        }
    }
}

impl Writer {
    /// This writer as if inbox-triage were off (or on): a test of either branch.
    #[cfg(test)]
    pub(crate) fn triage(self, triage: Triage) -> Writer {
        Writer { triage, ..self }
    }

    /// The writer of an automated outbox line `notes outbox file` files while inbox-triage is off:
    /// the writer that left it is gone, so it files as a runner filing its own row (gated and
    /// capped, no shortlist), named by the line's carried origin (`#origin/`, written only by
    /// [`inbox_followup`] for a vouched writer), else its `#from/` writer, else [`OUTBOX_ORIGIN`]:
    /// a named `added` is never read as the person's own add by the daily cap's count, whoever
    /// runs the pass.
    pub(crate) fn outbox_line(origin: Option<&str>, from: Option<&str>) -> Writer {
        Writer {
            automated: true,
            hand: false,
            ingest: false,
            runner: true,
            checked: Vec::new(),
            key: None,
            name: Some(origin.or(from).unwrap_or(OUTBOX_ORIGIN).to_string()),
            refused: None,
            from: from.map(str::to_string),
            person: false,
            session: false,
            triage: Triage::Off,
            queue: None,
        }
    }

    /// This writer, asking `queue` whether a live item holds a row like its own ([`overlap`]).
    pub(crate) fn asking(self, queue: Option<&str>) -> Writer {
        Writer {
            queue: queue.map(str::to_string),
            ..self
        }
    }

    /// An automated writer that is no hand session's own add or vouched tool, no ingest runner and
    /// no ingest-bypass red: its row is triage's to file. A hand session running any other script
    /// that vouches for its name is that script's row, automated, so it waits for triage too.
    pub(super) fn triages(&self) -> bool {
        let hand = self.hand
            && self
                .name
                .as_deref()
                .is_none_or(|n| CARRIED_ORIGINS.contains(&n));
        self.automated && !hand && !self.ingest && self.bypass().is_none()
    }

    /// A row triage files ([`Writer::triages`]) while inbox-triage reads the outbox: it goes there.
    pub(super) fn inboxes(&self) -> bool {
        self.triages() && self.triage.on()
    }

    /// A row triage would file while inbox-triage is off: nothing reads the outbox, so the writer
    /// files it on its board itself, gated and capped as triage gates a follow-up
    /// ([`Writer::gated`], [`Writer::capped`]), and a claude session self-checks it too
    /// ([`Writer::self_checks`]).
    pub(super) fn self_files(&self) -> bool {
        self.triages() && !self.triage.on()
    }

    /// The lane an add goes on: a writer filing its own row while triage is off puts an epic on
    /// the human sheet, where triage would have filed it ([`inbox_followup`] drops its `#agent`).
    pub(super) fn epic_lane(&self, text: &str, lane: Lane) -> Lane {
        if self.self_files() && crate::epics::is_epic(text) {
            Lane::Human
        } else {
            lane
        }
    }

    /// The writer vouched for a carried origin: a plan's phases (`--origin plan`) or agent-queue's
    /// story row (`--origin agent-queue`). A hand session files it directly, and a queue session's
    /// waits in the outbox carrying it ([`CARRIED_ORIGINS`]) while triage reads it.
    pub(super) fn carried(&self) -> bool {
        self.name
            .as_deref()
            .is_some_and(|n| CARRIED_ORIGINS.contains(&n))
    }

    /// The `added` event of a row this writer files on `lane`.
    pub(super) fn added_event(
        &self,
        name: &str,
        lane: Lane,
        row: &str,
        want: Option<&str>,
    ) -> crate::ingest::Event {
        let mut ev = crate::ingest::Event::row("added", name, "", lane.name(), row);
        ev.want = want.map(str::to_string);
        ev.origin = self.name.clone().filter(|_| lane == Lane::Agent);
        ev.why = self.added_why();
        ev
    }
}
