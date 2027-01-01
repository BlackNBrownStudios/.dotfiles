//! item_event: an item's write on the chain log (stage queue), naming the item, its project, its
//! row's key (item_row), its PR and merge commit, and its writer; and the dispatch wake an add or a
//! close sends. Every verb writes it in process (addrun.rs and the native verbs).
//!
//! `notes ingest record` and the wake are spawned after the queue lock is let go: notes waits on its own
//! lock with no bound, so a writer that held `.lock` through them held every reader behind it (an add did,
//! ar-12129; a move never). A child never inherits the lock either: a detached child of it would keep
//! `.lock` held after its holder let go (agent_queue_lock.bats, ar-5532). The wake is
//! lib/dispatch-wake.sh, run as a program: the wake file is written only there.
//!
//! Best effort, as chain_event was: a record that fails is a stderr line, never a failed verb.

use super::board::NOTES;
use super::hold;
use std::path::Path;
use std::process::{Command, Stdio};

/// One event: what happened to the item in `file`, and the words a caller adds.
pub struct Event<'a> {
    pub action: &'a str,
    pub file: &'a str,
    pub to: &'a str,
    pub why: &'a str,
    /// The writer the caller names; empty, `aq_by` (the entry's AGENT_QUEUE_BY) is.
    pub by: &'a str,
    pub aq_by: &'a str,
    /// lib/dispatch-wake.sh; empty sends no wake.
    pub wake_lib: &'a str,
}

/// The wake lib's name in the shared `lib/`.
pub(crate) const WAKE_LIB: &str = "dispatch-wake.sh";

/// A lifted hold starts back what it held: the wake, and a touch of fleet-dispatch's promote wake
/// (DISPATCH_PROMOTE_WAKE, else the notes state's board.changed), which fleet-promote.path watches, so the board
/// rows it readies are promoted now. Best effort, as the wake is.
pub fn dispatch_release_wake(why: &str) {
    dispatch_wake(why);
    let f = agent_core::paths::state_dir("DISPATCH_PROMOTE_WAKE", "notes/board.changed");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::File::options()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|w| w.set_modified(std::time::SystemTime::now()));
}

/// `dispatch-wake.sh <verb> <arg>`: `wake` or `holder` (the lease holder's) with a why, or
/// `release-holder` (agent-hold's release), whose arg is unused. Its failures are its own.
pub(crate) fn wake(lib: &str, verb: &str, why: &str) {
    if lib.is_empty() {
        return;
    }
    let mut cmd = Command::new("bash");
    cmd.args([lib, verb, why])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::output(&mut cmd);
}

/// Wake a fleet-dispatch kick (dispatch-wake.sh `wake`), `why` its reason.
pub fn dispatch_wake(why: &str) {
    dispatch_lib("wake", why);
}

/// `dispatch-wake.sh <verb> <arg>` from this checkout's lib; its failures are its own.
pub fn dispatch_lib(verb: &str, arg: &str) {
    match fleet_base::checkout::local() {
        Ok(l) => wake(&l.join("lib").join(WAKE_LIB).to_string_lossy(), verb, arg),
        Err(e) => eprintln!("dispatch wake: {e}"),
    }
}

/// chain_event: `notes ingest record --stage <stage> --action <action> --from <from> <flags> -- <text>`,
/// stdout dropped; a failure is one stderr line naming notes' own why.
pub fn chain_event(stage: &str, action: &str, from: &str, text: &str, flags: &[(&str, &str)]) {
    let or_dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let mut cmd = Command::new(NOTES);
    cmd.args([
        "ingest", "record", "--stage", stage, "--action", action, "--from",
    ])
    .arg(or_dash(from));
    for (k, val) in flags {
        cmd.args([k, val]);
    }
    cmd.arg("--")
        .arg(or_dash(text))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let err = match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => return,
        Ok(o) => String::from_utf8_lossy(&o.stderr)
            .trim_end_matches('\n')
            .to_string(),
        Err(e) => format!("{NOTES}: {e}"),
    };
    let err = if err.is_empty() {
        "notes ingest record failed"
    } else {
        &err
    };
    eprintln!("chain_event: {stage} {action} not recorded: {err}");
}

/// The event's record, with the wake an add to the queue or a close sends: the fleet-dispatch kick's
/// before the record, the lease holder's after it (a worker's own wake reaches no kick), so the
/// holder's import of that line wakes nothing more. An item started, set or claimed wakes nothing, so a
/// kick's own starts never wake the next kick.
pub fn record(e: &Event) {
    let f = e.file;
    let slug = hold::head(f, "slug");
    let woke = format!("{} {slug}", e.action);
    if (e.action == "item-added" && e.to == "queued") || e.to == "done" {
        wake(e.wake_lib, "wake", &woke);
    }
    let row = hold::item_row(f);
    let id = row.split_once(':').map_or("", |(_, k)| k);
    let title = match hold::head(f, "title") {
        t if !t.is_empty() => t,
        _ => hold::body(Path::new(f))
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
    };
    let (pr, sha) = (hold::head(f, "pr"), hold::head(f, "merged"));
    let mut flags: Vec<(&str, &str)> = vec![
        ("--item", &slug),
        ("--id", id),
        ("--pr", &pr),
        ("--sha", &sha),
    ];
    if e.by.is_empty() && !e.aq_by.is_empty() {
        flags.push(("--by", e.aq_by));
    }
    if !e.to.is_empty() {
        flags.push(("--to", e.to));
    }
    if !e.by.is_empty() {
        flags.push(("--by", e.by));
    }
    if !e.why.is_empty() {
        flags.push(("--why", e.why));
    }
    chain_event("queue", e.action, &hold::head(f, "project"), &title, &flags);
    if e.to == "done" {
        wake(e.wake_lib, "holder", &woke);
    }
}
