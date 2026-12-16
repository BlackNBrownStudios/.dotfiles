//! Whether inbox-triage reads the outbox, and the writers that file their own row while it is off
//! (ar-7321): with `agentctl enabled inbox-triage` exiting 1 nothing files an outbox line, so a
//! writer whose row would wait there files it on its board under triage's own checks.

use super::*;
use crate::admission;

/// A keyed filer triage files for proposes its key once, on the outbox path and while it files
/// its own row: an open outbox line under the key, or a triage drop of the same incident within
/// the window, holds the add, and the filer still takes exit 4 ([`proposed_earlier`]).
pub(super) fn keyed_earlier(
    p: &Profile,
    writer: &Writer,
    name: &str,
    text: &str,
) -> Result<Option<i32>> {
    let Some(k) = writer.key.as_deref().filter(|_| writer.triages()) else {
        return Ok(None);
    };
    if !proposed_earlier(p, name, k, text)? {
        return Ok(None);
    }
    println!("inboxed earlier: {text}");
    Ok(Some(EXIT_INBOXED))
}

/// The slug prefix of the item `agent-web-shot --walk` makes (`.local/lib/agent_web_walk.py`).
pub(crate) const WALK_ITEM: &str = "aw-walk-";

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
    /// paused), named by the line's carried origin (`#origin/`, written only by
    /// [`inbox_followup`] for a vouched writer), else its `#from/` writer, else [`OUTBOX_ORIGIN`]:
    /// a named `added` is never read as the person's own add, whoever runs the pass.
    pub(crate) fn outbox_line(origin: Option<&str>, from: Option<&str>) -> Writer {
        Writer {
            automated: true,
            ingest: false,
            runner: true,
            key: None,
            cause: None,
            name: Some(origin.or(from).unwrap_or(OUTBOX_ORIGIN).to_string()),
            refused: None,
            from: from.map(str::to_string),
            person: false,
            session: false,
            triage: Triage::Off,
            queue: None,
            pr: None,
        }
    }

    /// This writer, asking `queue` whether a live item holds a row like its own ([`overlap`]).
    pub(crate) fn asking(self, queue: Option<&str>) -> Writer {
        Writer {
            queue: queue.map(str::to_string),
            ..self
        }
    }

    /// An automated writer, any claude session the human's own included, that is no intake runner:
    /// its row is triage's to file. Which way it goes is the one switch,
    /// whether inbox-triage reads the outbox ([`Writer::inboxes`] or [`Writer::self_files`]).
    pub(super) fn triages(&self) -> bool {
        self.automated && !self.ingest
    }

    /// A row triage files ([`Writer::triages`]) while inbox-triage reads the outbox: it goes there.
    pub(crate) fn inboxes(&self) -> bool {
        self.triages() && self.triage.on()
    }

    /// Whether this writer's row with `details` goes to the outbox ([`Writer::inboxes`]). One row
    /// files at once instead: agent-queue's story row of an `agent-web-shot --walk` item (its
    /// `item:` detail starts [`WALK_ITEM`]), while `notes-admit-walk` is on. The walk tags that row
    /// and drops it before it ends, which it cannot do to an outbox line (ask HyR3Vo, ar-9999).
    pub(super) fn inboxes_row(&self, details: &[String]) -> bool {
        self.inboxes() && !self.walk_story(details)
    }

    fn walk_story(&self, details: &[String]) -> bool {
        self.name.as_deref() == Some(crate::ingest::ORIGIN_STORY)
            && details.iter().any(|d| {
                d.strip_prefix("item: ")
                    .is_some_and(|slug| slug.starts_with(WALK_ITEM))
            })
            && admission::exempt(admission::ADMIT_WALK)
    }

    /// A row triage would file while inbox-triage is off: nothing reads the outbox, so the writer
    /// files it on its board itself, gated and paused as triage gates a follow-up
    /// ([`Writer::gated`], [`Writer::held_by_pause`]), and a claude session's is held to triage's grammar
    /// ([`Writer::held_to_grammar`]).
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
    /// story row (`--origin agent-queue`). It waits in the outbox carrying the origin
    /// ([`CARRIED_ORIGINS`]) while triage reads it, and passes the gate and the pause by it either way.
    pub(super) fn carried(&self) -> bool {
        self.name
            .as_deref()
            .is_some_and(|n| CARRIED_ORIGINS.contains(&n))
    }
}
