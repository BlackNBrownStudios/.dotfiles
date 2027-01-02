//! The helpers the native add and the verbs share: the map, die, the account and model an item
//! records, reopened.

use super::addcheck;
use super::admitops::v;
use super::cli::EX_NO;
use super::{hold, story};
use crate::machine::Machine;
use fleet_base::call::Call;
use project_map::Registry;
use std::path::PathBuf;

/// The map file `--map` names (the entry's AQ_MAP), else the one every reader finds.
pub(super) fn map_file(c: &Call) -> PathBuf {
    match v(c, "--map") {
        "" => project_map::map_path(),
        m => m.into(),
    }
}

/// The project map at [`map_file`].
pub(super) fn map(c: &Call) -> Option<Registry> {
    Registry::from_path(&map_file(c))
}

/// An op's task text, read whole from stdin (argv caps it at 128 KiB).
pub(super) fn stdin_text(op: &str) -> Result<String, String> {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
        .map_err(|e| format!("{op}: the task text on stdin: {e}"))?;
    Ok(text)
}

/// A program's exit and its trimmed stdout, stdin and stderr shut.
pub(super) fn sh(prog: &str, args: &[&str]) -> (i32, String) {
    hold::run(prog, args, &[])
}

/// This machine, its profile from PROJECT_MACHINE_PROFILE or notes.
pub(super) fn machine() -> Machine<'static> {
    Machine::new(std::env::var("PROJECT_MACHINE_PROFILE").ok(), &sh)
}

/// A refusal as die said it: on stderr, exit 1.
pub(super) fn die(why: impl std::fmt::Display) -> i32 {
    note(why);
    EX_NO
}

/// A line `agent-queue: <why>` on stderr, or kept for hub-core when the verb runs in its process (hub.rs).
pub(super) fn note(why: impl std::fmt::Display) {
    fleet_base::stream::err_line(&format!("agent-queue: {why}"));
}

/// The reason list notes reads: NOTES_PRIORITY_REASONS, else ~/.config/inbox-triage/rules/priority-reasons.tsv.
pub(super) fn why_reasons() -> Result<String, String> {
    let path = std::env::var_os("NOTES_PRIORITY_REASONS").map_or_else(
        || agent_core::session::home().join(".config/inbox-triage/rules/priority-reasons.tsv"),
        std::path::PathBuf::from,
    );
    std::fs::read_to_string(&path)
        .map_err(|e| format!("--why: the reason list {}: {e}", path.display()))
}

/// The account an item records: the one given, else for an item with a session id the caller's,
/// from CLAUDE_CONFIG_DIR (claude_account).
pub(super) fn account(given: &str, sid: &str) -> String {
    match given {
        "" if !sid.is_empty() => agent_core::account::name_of(
            &std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_default(),
            &agent_core::account::load(),
        ),
        a => a.to_string(),
    }
}

/// The model a Claude session runs on, read off its transcript (agent-core's main_model), for an
/// item its own add or claim starts: fleet-dispatch start stamps model= on what it starts, and a
/// hand session's item carried none, so the models report read it as unrecorded until the
/// session's outcome row was written at its end. Empty with no session, an agent other than
/// claude, or a transcript with no turn yet.
pub(super) fn model(agent: &str, sid: &str) -> String {
    if sid.is_empty() || !matches!(agent, "" | "claude") {
        return String::new();
    }
    agent_core::session::transcript(sid)
        .map(|t| agent_core::transcript::main_model(&t))
        .unwrap_or_default()
}

/// reopened over the row as `notes board --json --id` prints it: every profile's, open or closed.
pub(super) fn reopened(row: &str, finished: &str) -> i32 {
    let key = row.rsplit(':').next().unwrap_or(row);
    let feed = story::board_feed(&story::Real, key).and_then(|out| fleet_base::json::parse(&out));
    addcheck::reopened(feed.as_ref(), row, finished)
}
