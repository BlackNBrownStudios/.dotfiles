//! The store op of an add's owner check (addcheck.rs), `owner-check`, which notes-cli and the
//! dispatch and land gates call; and the helpers the native add and the verbs share (the map, die,
//! the account and model an item records, reopened). The op takes its values as flags.
//!
//! Exit: 0 done (a warning on stderr); 1 a refusal as die said it (`agent-queue: <why>` on stderr);
//! addcheck::EX_OWNED a row another item works; 64 a bad call.

use super::addcheck::{self, Checks};
use super::admitops::v;
use super::cli::{read_shared, QueueCall, EX_NO};
use super::{hold, owners, story};
use crate::machine::Machine;
use fleet_base::call::Call;
use fleet_base::clock;
use project_map::Registry;
use std::path::{Path, PathBuf};

/// The add check op and its own flags.
const OPS: [(&str, &[&str]); 1] = [(
    "owner-check",
    &[
        "--self",
        "--me",
        "--own-plan",
        "--tags",
        "--from",
        "--pr",
        "--plan",
        "--phases",
        "--line",
        "--story-board",
        "--story-row",
        "--running",
        "--project",
        "--area",
        "--held",
    ],
)];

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
    super::hub::said(format!("agent-queue: {why}"));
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

/// `owner-check`: the owner checks the values name, the queue read once; a refusal on stderr.
fn op_owner_check(c: &Call) -> Result<i32, String> {
    let q = Checks {
        slug: v(c, "--self"),
        me: v(c, "--me"),
        own_plan: v(c, "--own-plan"),
        tags: v(c, "--tags"),
        from: v(c, "--from"),
        pr: v(c, "--pr"),
        plan: v(c, "--plan"),
        phases: v(c, "--phases"),
        line: v(c, "--line"),
        story_board: v(c, "--story-board"),
        story_row: v(c, "--story-row"),
        running: v(c, "--running"),
        project: v(c, "--project"),
        area: v(c, "--area"),
    };
    let steps = q.steps();
    if steps.is_empty() {
        return Ok(0);
    }
    let dir = Path::new(c.need("--dir")?);
    let said = match read_shared(c, dir, || owners::active_items(dir))? {
        Ok(items) => addcheck::check(&items, &q, &steps)?,
        Err(_busy) => addcheck::unread(&q, &steps),
    };
    if let Some(l) = &said.err {
        eprintln!("{l}");
    }
    Ok(said.rc)
}

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned(&OPS)? {
        return Some(Err(e));
    }
    Some(op_owner_check(c))
}

#[cfg(test)]
mod tests {
    use super::super::cli::run;
    use fleet_base::test_util::{write, Scratch};

    fn exit(dir: &std::path::Path, args: &[&str]) -> i32 {
        let mut v: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        v.extend(["--dir".into(), dir.display().to_string()]);
        run(&v)
    }

    #[test]
    fn the_add_check_ops_keep_their_exits() {
        let s = Scratch::new("addops");
        let d = &s.0;
        write(&d.join("running/1-a.md"), "slug: a\nrow: ar:ar-1\n---\nx\n");
        let check = |extra: &[&str]| {
            let mut a = vec!["owner-check", "--held", "--self", "new"];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(check(&[]), 0, "no value, no check");
        assert_eq!(check(&["--from", "board:ar:ar-1"]), addcheck::EX_OWNED);
        assert_eq!(
            check(&["--story-board", "ar", "--story-row", "ar-1"]),
            addcheck::EX_OWNED
        );
        assert_eq!(check(&["--story-board", "ar", "--story-row", "ar-2"]), 0);
        assert_eq!(check(&["--nope", "x"]), fleet_base::call::EX_USAGE);
    }

    /// A queue lock that stays busy: the check could not run, so the call stops as the bash `|| die
    /// "could not check ..."` did after live_owner's subshell exited LOCK_BUSY; the area check, a
    /// warning only, goes on.
    #[test]
    fn a_busy_queue_stops_the_check_and_lets_the_area_warning_go_on() {
        let s = Scratch::new("addops-busy");
        let d = &s.0;
        write(
            &d.join("running/1-a.md"),
            "slug: a
---
x
",
        );
        let held = std::fs::File::create(d.join(".lock")).unwrap();
        held.lock().unwrap();
        let (cmd, caller) = (
            std::process::id().to_string(),
            std::os::unix::process::parent_id().to_string(),
        );
        let (miss, procs) = (d.join("miss.jsonl"), d.join("no-table"));
        let (miss, procs) = (miss.to_str().unwrap(), procs.to_str().unwrap());
        let busy = |extra: &[&str]| {
            let mut a = vec![
                "owner-check",
                "--self",
                "new",
                "--wait",
                "1",
                "--miss-log",
                miss,
                "--proc-locks",
                procs,
                "--cmd-pid",
                &cmd,
                "--caller-pid",
                &caller,
            ];
            a.extend(extra);
            exit(d, &a)
        };
        assert_eq!(busy(&["--tags", "cause:ci-1"]), 1);
        assert_eq!(busy(&["--project", "p", "--area", "ui"]), 0);
        assert!(
            std::fs::read_to_string(d.join("miss.jsonl")).is_ok(),
            "the miss is logged"
        );
    }

    use super::addcheck;
}
