//! The red-main hold on a merge-queue enqueue. On a queue base, main reads red when one test failed on the merge_group
//! runs of two PRs built on one base sha (hub-cases red-main, over the CI case ledger). Every entry enqueued then fails on
//! that test and cancels the entries behind it: on 2026-12-17 two red mains made all 17 failed queue runs of the day
//! (ar-10273). While a red reads that the PR's changed files do not fix (they name the test file or its subject) and the
//! PR's own pull_request run has not passed since the red began (hub-cases --head), the land does not enqueue: the entry
//! reads the ledger again once a QUEUE_POLL, up to RED_MAIN_WAIT s, then exits EX_TEMPFAIL naming each red test. A later
//! pass of the test on that base or a newer one clears it, or, once `<remote>/<base>` deleted or renamed its file, a
//! later run of its tier with no file of that name (--tip). No hub-cases, an unreadable ledger or unreadable files hold
//! nothing (a worker machine has no ledger): a line says so and the land goes on.

use std::process::Command;

use super::ctx::{piped, Ctx};
use super::{Gate, Stop};
use crate::land::plumb::lastline;

/// The base is still red with time left: the landing waits and asks again.
pub const WAIT: i32 = 4; // mechanism: read by the landing's red-main wait alone

/// One read. AGAIN once an earlier read said the base is red, LEFT the seconds the wait has, POLL the seconds between
/// reads, and FILES the scratch file that keeps the PR's changed files between them, so a wait asks the forge once.
// gate: al-red-main
pub fn gate(c: &Ctx, again: bool, left: u64, poll: u64, files: &str) -> Gate {
    let (pr, base) = (&c.pr, &c.base);
    let open = |why: String| {
        eprintln!("red-main: {why}, so no red main is read; enqueueing");
        Ok(())
    };
    if !crate::queue::writers::on_path("hub-cases") {
        return open("no hub-cases on this machine".into());
    }
    let changed = if again {
        std::fs::read_to_string(files).map_err(|e| e.to_string())
    } else {
        c.files().inspect(|f| {
            // Kept for the next read, which goes on with a line when it is missing.
            let _ = std::fs::write(files, f);
        })
    };
    let Ok(changed) = changed else {
        return open(format!("#{pr}'s changed files are unreadable"));
    };
    let mut cmd = Command::new("hub-cases");
    let repo = c.nwo().unwrap_or(&c.repo);
    cmd.args(["red-main", "--repo", repo, "--base", base]);
    // A fork's branch name is not this repo's, so its pull_request runs are not looked up.
    if !c.cross {
        cmd.args(["--head", &c.head_ref]);
    }
    // git in this checkout names the test files the base deleted or renamed since a red began.
    cmd.args(["--tip", &c.onto()]);
    let (rc, out, err) = piped(cmd.args(["--files", "-"]), &format!("{changed}\n"));
    match rc {
        0 => {
            if again {
                println!("red-main: {base} reads green again; enqueueing");
            }
            Ok(())
        }
        1 => red(c, again, left, poll, &format!("{out}{err}")),
        _ => {
            let why = lastline(if err.is_empty() { &out } else { &err });
            open(format!(
                "hub-cases red-main could not read the ledger ({why})"
            ))
        }
    }
}

fn red(c: &Ctx, again: bool, left: u64, poll: u64, tests: &str) -> Gate {
    let (pr, base) = (&c.pr, &c.base);
    // A re-run of a PR already queued holds nothing: the entry is in, and "not enqueued" would be false.
    let queued = || {
        c.op("pr-queued-id", &["--base", base], &[])
            .is_ok_and(|id| !id.is_empty())
    };
    if !again && queued() {
        println!("red-main: {base} reads red, but #{pr} is already in its merge queue, so nothing is held");
        return Ok(());
    }
    if left == 0 {
        eprintln!("{tests}");
        eprintln!("agent-land: red-main: {base} is red on the test above and #{pr} changes neither its file nor its subject, and its own run has not passed that test since, so it is not enqueued (it would fail the same way and cancel the entries behind it). Nothing merged: re-run once a fix lands, or put the fix in this PR");
        return Err(Stop::Exit(fleet_base::EX_TEMPFAIL));
    }
    if !again {
        println!("{tests}");
        println!(
            "red-main: {base} is red; #{pr} waits for a pass, a read per {poll}s, up to {left}s"
        );
    }
    Err(Stop::Exit(WAIT))
}
