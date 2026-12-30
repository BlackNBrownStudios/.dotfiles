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

/// The approved-plan ledger in the plans store: one `{plan, session}` line per plan the human
/// approved, written by `.claude/hooks/plan-approved.sh` (never for a headless run).
pub(crate) const APPROVED_LEDGER: &str = "approved.jsonl";

/// Whether `text` is an epic tagged `#plan/<slug>` whose plan `ledger` records as approved in
/// `session`, and whose `epic: new` line is `text` without that tag (the line plan-phases.sh
/// `plan_epic_propose` adds). An unreadable ledger or plan is no approval.
pub(super) fn approved_in(ledger: &std::path::Path, session: &str, text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(slug) = words
        .iter()
        .find_map(|w| w.strip_prefix("#plan/"))
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let title: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !w.starts_with("#plan/"))
        .collect();
    if !title.first().is_some_and(|w| w.starts_with("epic(")) {
        return false;
    }
    let plan_file = format!("{slug}.md");
    let Ok(lines) = fs::read_to_string(ledger) else {
        return false;
    };
    lines
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["session"].as_str() == Some(session))
        .filter_map(|v| v["plan"].as_str().map(std::path::PathBuf::from))
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy() == plan_file)
        })
        .any(|p| {
            fs::read_to_string(&p).is_ok_and(|plan| {
                plan.lines().any(|l| {
                    l.trim()
                        .strip_prefix("epic: new ")
                        .is_some_and(|t| t.split_whitespace().eq(title.iter().copied()))
                })
            })
        })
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
            board_only: false,
            cause: None,
            name: Some(origin.or(from).unwrap_or(OUTBOX_ORIGIN).to_string()),
            refused: None,
            from: from.map(str::to_string),
            person: false,
            session: false,
            attended: None,
            approvals: None,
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
    /// its row is triage's to file, bar the admission rows [`Writer::inboxes_row`] reads. Which way
    /// it goes is the one switch, whether inbox-triage reads the outbox ([`Writer::inboxes`] or
    /// [`Writer::self_files`]).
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
    /// The `epic: new` of a plan the human approved in this session files at once too
    /// ([`Writer::approved_plan_epic`]), and so does a plan's phase row ([`Writer::plan_phase_row`])
    /// and agent-land's record row of a merged PR ([`Writer::landed_row`]).
    pub(super) fn inboxes_row(&self, text: &str, details: &[String]) -> bool {
        self.inboxes()
            && !self.walk_story(details)
            && !self.approved_plan_epic(text)
            && !self.plan_phase_row()
            && !self.landed_row()
    }

    /// agent-land's record row (the vouched `--origin agent-land`) of a PR it merged for an item
    /// with no board row, while `notes-admit-landed` is on: agent-land closes it in the same
    /// landing with the merge as proof, so the version roll and `hub releases check` name the PR
    /// (ar-10649). It records work already done, so triage, the evidence gate and the pause have
    /// nothing to decide, and an outbox line would have no id to close.
    pub(super) fn landed_row(&self) -> bool {
        self.name.as_deref() == Some(ORIGIN_LANDED) && admission::exempt(admission::ADMIT_LANDED)
    }

    /// A phase row of `agent-queue add --plan` (the vouched `--origin plan`), while
    /// `notes-admit-plan-phase` is on: the add gates each later phase's row on the row before it
    /// (`#after/<id>`), and an outbox line has no id to gate on, so the whole chain would be queued
    /// as items instead (ar-10518). The plan is the record, and a phase never went through triage.
    fn plan_phase_row(&self) -> bool {
        self.name.as_deref() == Some(ORIGIN_PLAN) && admission::exempt(admission::ADMIT_PLAN_PHASE)
    }

    /// A session the human opened filing the `epic: new` of a plan the human approved in it, while
    /// `notes-plan-approved-epic` is on: the approval is the human's go-ahead, so the plan's chain
    /// is not held behind inbox-triage (planning.md, Epic:). A dispatched, headless or runner
    /// writer has no `attended` session, so its epic still waits in the outbox.
    pub(super) fn approved_plan_epic(&self, text: &str) -> bool {
        let (Some(session), Some(ledger)) = (self.attended.as_deref(), self.approvals.as_deref())
        else {
            return false;
        };
        admission::exempt(admission::PLAN_APPROVED_EPIC) && approved_in(ledger, session, text)
    }

    /// The refusals a row that skips the outbox meets before anything is written: an epic on the
    /// agent board ([`refuse_epic_on_board`]), and for an approved plan's epic
    /// ([`Writer::approved_plan_epic`]) the system and standing-epic checks a session's own epic
    /// meets with triage off. `board` is the board's name and project dir.
    pub(super) fn refuse_direct(
        &self,
        inbox: bool,
        lane: Lane,
        text: &str,
        board: (&str, &Path),
        systems: Option<&str>,
    ) -> Result<()> {
        if inbox {
            return Ok(());
        }
        refuse_epic_on_board(lane, &[text])?;
        if self.approved_plan_epic(text) {
            let (name, dir) = board;
            let canon = dir.file_name().map_or(name.into(), |n| n.to_string_lossy());
            refuse_unknown_system(text, &canon, systems)?;
            session_grammar(&format!("- [ ] {text}"))?;
        }
        Ok(())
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
