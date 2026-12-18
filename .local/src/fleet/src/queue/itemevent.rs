//! item_event: an item's write on the chain log (stage queue), naming the item, its project, its
//! row's key (item_row), its PR and merge commit, and its writer; and the dispatch wake an add or a
//! close sends. The add writes it in process (addrun.rs); every other verb calls the `item-event` op.
//!
//! `notes ingest record` is spawned by the process that holds the queue lock, so every chain log line
//! is written by the lock's holder, and it never inherits the lock: a detached child of it would keep
//! `.lock` held after its holder let go (agent_queue_lock.bats, ar-5532). The wake is
//! lib/dispatch-wake.sh's, run through bash: its store dir is written only by that file (store_dir --write).
//!
//! Best effort, as chain_event was: a record that fails is a stderr line, never a failed verb.

use super::admitops::v;
use super::board::NOTES;
use super::hold;
use crate::call::Call;
use std::fs::File;
use std::os::fd::FromRawFd;
use std::path::Path;
use std::process::{Command, Stdio};

/// The op and its own flags.
pub const OPS: [(&str, &[&str]); 1] = [(
    "item-event",
    &[
        "--action",
        "--file",
        "--to",
        "--why",
        "--by",
        "--aq-by",
        "--wake-lib",
        "--fd",
    ],
)];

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

/// `dispatch_wake <why>` or another of the wake lib's functions, its failures its own.
fn wake(lib: &str, func: &str, why: &str) {
    if lib.is_empty() {
        return;
    }
    let mut cmd = Command::new("bash");
    cmd.args([
        "-c",
        &format!(". \"$1\" && {func} \"$2\""),
        "item-event",
        lib,
        why,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    let _ = crate::output(&mut cmd);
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
    let err = match crate::output(&mut cmd) {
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
        wake(e.wake_lib, "dispatch_wake", &woke);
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
        wake(e.wake_lib, "dispatch_wake_holder", &woke);
    }
}

/// `item-event --action --file [--to] [--why] [--by] --aq-by --wake-lib --fd N`: [`record`] for a
/// bash verb that holds the queue lock on its fd N. This process holds it on a close-on-exec copy
/// and lets fd N go, so notes runs as a child of a holder and inherits none.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned(&OPS)? {
        return Some(Err(e));
    }
    Some((|| {
        let fd: i32 = match v(c, "--fd") {
            "" => None,
            n => Some(n.parse().map_err(|_| "--fd is a descriptor number")?),
        }
        .unwrap_or(-1);
        // SAFETY: the bash wrapper passes this process its open fd N on <dir>/.lock; the copy shares
        // its open file description, so the lock stays held here and in the bash after N closes.
        let _held = (fd >= 0)
            .then(|| unsafe { File::from_raw_fd(fd) })
            .map(|f| f.try_clone())
            .transpose()
            .map_err(|e| format!("item-event: the queue lock on fd {fd}: {e}"))?;
        record(&Event {
            action: c.need("--action")?,
            file: c.need("--file")?,
            to: v(c, "--to"),
            why: v(c, "--why"),
            by: v(c, "--by"),
            aq_by: v(c, "--aq-by"),
            wake_lib: v(c, "--wake-lib"),
        });
        Ok(0)
    })())
}
