//! The chain event log: one JSONL event per line an intake step moved, filed or left, and per
//! row a CLI verb wrote, at `<state_dir>/ingest.jsonl`. It is the one source for "what happened
//! to this row": `notes log` and the inbox status page read it, and the triager's eval scores
//! against it. Hand edits never pass through here; vault git history holds those. Runtime
//! state, so it lives outside the vault, as the rule on telemetry in `notes-system` says.

use crate::config::Profile;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod read;
mod store;
mod view;
pub use read::*;
pub use store::*;
pub use view::*;

/// One intake step on one line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    /// RFC 3339, local time.
    pub ts: String,
    /// Intake: `split` (a list became one line per ask, `why` its size), `moved` (outbox or Focus -> an inbox), `filed`, `dup`, `planned`, `left` (waits
    /// for the human) or `refused` (a write the CLI turned down). A verb's write to a row:
    /// `added`, `edited`, `detailed`, `tagged`, `started`, `unstarted`, `toggled` (a Focus row), `done`, `dropped`, `restored` (a dropped inbox line put back), `reopened` (its `why` is the reason the close was false), `placed` (another
    /// version on the same sheet), `rehomed` (another project), `removed` (left Focus undone),
    /// `swept` or `archived`.
    pub action: String,
    /// Where the line was: `outbox`, `focus`, or the project whose inbox held it.
    pub from: String,
    /// The project it went to; empty when it stayed.
    #[serde(default)]
    pub to: String,
    /// `human` or `agent` for a filing; empty otherwise.
    #[serde(default)]
    pub lane: String,
    /// The line's words.
    pub text: String,
    /// The join key of an intake or row-write event ([`Event::is_intake`]): the line's words folded
    /// ([`agent_core::lines::fold_line`]), stamped once on write ([`append`]), so a capture, its
    /// move and its filing join by one field before the line has a row id. Chain steps join by row
    /// id or item and carry none. [`Event::line_key`] reads it. An event that closes an outbox
    /// line (`dropped`, `answered`) sets it from that line's words even where it shows others
    /// (`outbox::closes`); a `dup` row write is keyed by its twin row and closes no line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The row id it was filed as, or the open row it joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Why it stayed, for `left` and `refused`; how the sweep decided a `moved`, `filed` or
    /// `dup` (`#p: tag`, `id answer`, `typed`, or `model: <its why>`); a `split`'s line count; a
    /// `sweep`'s counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// For `filed`: the first row's words as filed ([`row_words`]). For `edited`: the row's new
    /// words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// Who wrote it ([`by`]).
    #[serde(default)]
    pub by: String,
    /// Which step of the chain from intake to landed the write is about: `intake` (a line
    /// moved or filed), `backlog` (a verb's write to a row), `queue` (an agent-queue item),
    /// `dispatch` (fleet-dispatch starting, reaping or settling, or `skipped`: a dispatch gate held a
    /// row or item back, `why` is `gate=<id>[ judge_call=<hex>]`) or `land` (a merge).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The channel a human's want entered by (`--want`), on the write that stamped `#requested`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
    /// For an `added` agent row: its writer, `ptask add --origin`, else the agentctl runner.
    /// [`ORIGIN_STORY`] is a story row, the board's copy of a queue item added already started,
    /// which `notes log --steps` leaves out of the backlog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// For an `added` row: the live agent-queue item whose row it overlaps (`project_tasks::overlap`),
    /// which the add holds a queued item after or flags on a running one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlaps: Option<String>,
    /// The agent-queue item the write belongs to or names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// The Claude session that wrote it, in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The pull request, `owner/repo#N` or a bare number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// The merge commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    /// For a `left` line: the projects the lines written beside it were filed to, which a
    /// later sweep that asks it again shows the router, since those lines left with their rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
}

/// `v` trimmed, or `None` when that leaves nothing.
pub fn set(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// The `--origin` agent-queue files a story row with (`file_story`): a mirror of work already
/// started, never a row that waited on the backlog.
pub const ORIGIN_STORY: &str = "agent-queue";

/// The stages the inbox page and the board channel read: intake's own lines ([`Event::new`]) and the row
/// writes ([`Event::row`], stage `backlog`). Every other ledger stage the pipeline (the factory definition's) names is
/// a chain step that `notes ingest record --stage` writes, so a stage added there stays off the page.
const INTAKE_STAGES: [&str; 2] = ["intake", "backlog"];

impl Event {
    pub fn new(action: &str, from: &str, to: &str, text: &str) -> Self {
        let (item, session, runner) = derived();
        Event {
            ts: chrono::Local::now().to_rfc3339(),
            action: action.into(),
            from: from.into(),
            to: to.into(),
            text: text.trim().into(),
            by: by(item.as_deref(), session.as_deref(), runner.as_deref()),
            stage: Some("intake".into()),
            item: set(item.as_deref()),
            session_id: set(session.as_deref()),
            ..Default::default()
        }
    }

    /// A verb's write to the row `line`, on `lane` when the write has one.
    pub fn row(action: &str, from: &str, to: &str, lane: &str, line: &str) -> Self {
        Event {
            lane: lane.into(),
            id: crate::md::row_id(line),
            // A line put on the outbox is a capture the sweep has yet to file, not a row.
            stage: Some(
                if from == "outbox" {
                    "intake"
                } else {
                    "backlog"
                }
                .into(),
            ),
            ..Event::new(action, from, to, &crate::md::task_text(line))
        }
    }

    /// `done`'s proof stamp (`pr:<N> commit:<sha>`) as the event's `pr` and `sha`.
    pub fn proof(mut self, stamp: &str) -> Self {
        let tok = |k: &str| {
            stamp
                .split_whitespace()
                .find_map(|w| w.strip_prefix(k))
                .and_then(|v| set(Some(v)))
        };
        self.pr = tok("pr:");
        self.sha = tok("commit:");
        self
    }

    /// The words a reader joins this event's line by: the stamped [`Event::key`], else the text
    /// folded. The fold fallback reads events written before the key (2026-12-07); drop it once
    /// [`KEEP_DAYS`] have passed, on or after 2026-12-15.
    pub fn line_key(&self) -> String {
        self.key
            .clone()
            .unwrap_or_else(|| agent_core::lines::fold_line(&self.text))
    }

    /// Whether it is a verb's write to a board row ([`Event::row`] from a project's board, stage
    /// `backlog`), not a step on a line that waits in the outbox or an inbox.
    pub fn is_row_write(&self) -> bool {
        self.stage.as_deref() == Some("backlog")
    }

    /// Whether the inbox page and the board channel read it: intake and row writes, not the
    /// chain steps (promote, queue, dispatch, land) that `notes ingest record --stage` writes.
    pub fn is_intake(&self) -> bool {
        self.stage
            .as_deref()
            .is_none_or(|s| INTAKE_STAGES.contains(&s))
    }
}

/// Who a write belongs to: the queue item, else the session's first 8 characters, else the
/// agentctl runner it runs under (`AGENTCTL_NAME`, so a sweep's filing is `inbox-triage`), else
/// `human`.
fn by(item: Option<&str>, session: Option<&str>, runner: Option<&str>) -> String {
    set(item)
        .or_else(|| set(session).map(|s| s.chars().take(8).collect()))
        .or_else(|| set(runner))
        .unwrap_or_else(|| "human".into())
}

/// [`by`] for this process's derived caller: the name a `#from/` tag on a session's follow-up carries.
pub fn writer() -> String {
    let (item, session, runner) = derived();
    by(item.as_deref(), session.as_deref(), runner.as_deref())
}

/// This process's item, session and runner as the derived caller names them (agent-core `caller`),
/// never the environment's say-so: the same three the row writer's class is read from.
fn derived() -> (Option<String>, Option<String>, Option<String>) {
    crate::project_tasks::Writer::parts(
        &agent_core::caller::current(),
        std::env::var("AGENTCTL_NAME")
            .ok()
            .filter(|v| !v.trim().is_empty()),
    )
}

pub fn path(p: &Profile) -> PathBuf {
    p.state_dir.join("ingest.jsonl")
}

/// A row's words as the record keeps them: its text without the hashtags, so a tag edit
/// (`#plan` off, a size) leaves them as filed, and a new type, area or title does not.
pub fn row_words(line: &str) -> String {
    let text = crate::md::task_text(line);
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests;
