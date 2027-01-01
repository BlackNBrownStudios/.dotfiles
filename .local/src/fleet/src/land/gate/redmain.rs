//! The red-main hold on a merge-queue enqueue. On a queue base, main reads red when one test failed on the merge_group
//! runs of two PRs built on one base sha (hub-cases red-main, over the CI case ledger). Every entry enqueued then fails on
//! that test and cancels the entries behind it: on 2026-12-17 two red mains made all 17 failed queue runs of the day
//! (ar-10273). While a red reads that the PR's changed files do not fix (they name the test file or its subject) and the
//! PR's own pull_request run has not passed since the red began (hub-cases --head), the land does not enqueue: the entry
//! reads the ledger again once a QUEUE_POLL, up to RED_MAIN_WAIT s, then exits EX_TEMPFAIL naming each red test. A later
//! pass of the test on that base or a newer one clears it, or, once `<remote>/<base>` deleted or renamed its file, a
//! later run of its tier with no file of that name (--tip). No hub-cases, an unreadable ledger or unreadable files on the
//! first read hold nothing (a worker machine has no ledger): a line says so and the land goes on. An unread ledger is
//! never a green main, though: a read killed by a signal stops the land with EX_TEMPFAIL, and a read that fails after
//! an earlier one said red keeps the red (ar-12648: a SIGTERM to hub-cases mid-wait enqueued a PR on a red main).

use std::process::Command;

use super::ctx::{piped, Ctx};
use super::{Gate, Stop};
use crate::land::plumb::lastline;

/// The base is still red with time left: the landing waits and asks again.
pub const WAIT: i32 = 4; // mechanism: read by the landing's red-main wait alone

/// The base is red and the PR sits in its merge queue already: the landing goes on, and leaves it where it is.
pub const KEEP: i32 = 5; // mechanism: read by the landing's red-main wait alone

/// One read. AGAIN once an earlier read said the base is red, LEFT the seconds the wait has, POLL the seconds between
/// reads, and FILES the scratch file that keeps the PR's changed files between them, so a wait asks the forge once.
// gate: al-red-main
pub fn gate(c: &Ctx, again: bool, left: u64, poll: u64, files: &str) -> Gate {
    if !fleet_store::queue::writers::on_path("hub-cases") {
        return open("no hub-cases on this machine");
    }
    // A later read takes the files the first one kept, and asks the forge again when they are gone.
    let kept = again.then(|| std::fs::read_to_string(files).ok()).flatten();
    let changed = kept.map(Ok).unwrap_or_else(|| {
        c.files().inspect(|f| {
            // lossy: a later read asks the forge again when the kept list is not there
            let _ = std::fs::write(files, f);
        })
    });
    let changed = match changed {
        Ok(changed) => changed,
        Err(e) => {
            let why = format!("#{}'s changed files are unreadable ({e})", c.pr);
            return if again {
                still_red(c, left, poll, &why)
            } else {
                open(&why)
            };
        }
    };
    read(c, again, left, poll, &changed)
}

/// No red main could be read before any read said red: the land goes on, with a line saying why.
fn open(why: &str) -> Gate {
    eprintln!("red-main: {why}, so no red main is read; enqueueing");
    Ok(())
}

/// One `hub-cases red-main` read of the base, the PR's CHANGED files on its stdin, and what the land does on its answer.
fn read(c: &Ctx, again: bool, left: u64, poll: u64, changed: &str) -> Gate {
    let (pr, base) = (&c.pr, &c.base);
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
        rc if rc > 128 => {
            eprintln!("agent-land: red-main: the ledger read was interrupted (hub-cases killed by signal {}), and an unread ledger is not a green {base}, so #{pr} is not enqueued. Nothing merged: re-run agent-land", rc - 128);
            Err(Stop::Exit(fleet_base::EX_TEMPFAIL))
        }
        _ => {
            let why = format!(
                "hub-cases red-main could not read the ledger ({})",
                lastline(if err.is_empty() { &out } else { &err })
            );
            if again {
                still_red(c, left, poll, &why)
            } else {
                open(&why)
            }
        }
    }
}

/// A read after a red that could not be made (WHY): the last read said red, and a failed read leaves it red.
fn still_red(c: &Ctx, left: u64, poll: u64, why: &str) -> Gate {
    let why = format!(
        "red-main: {why}; the last read was red, so #{} still waits",
        c.pr
    );
    if left > 0 {
        eprintln!("{why}");
    }
    red(c, true, left, poll, &why)
}

fn red(c: &Ctx, again: bool, left: u64, poll: u64, tests: &str) -> Gate {
    let (pr, base) = (&c.pr, &c.base);
    // A re-run of a PR already queued holds nothing: the entry is in, and "not enqueued" would be false.
    let queued = || c.queued_id(base).is_ok_and(|id| !id.is_empty());
    if !again && queued() {
        println!("red-main: {base} reads red, but #{pr} is already in its merge queue, so nothing is held");
        return Err(Stop::Exit(KEEP));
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

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    const RED: &str = "a.bats: x failed on the merge queue runs of #1, #2 built on d72bc04a";

    fn ctx() -> Ctx {
        Ctx {
            pr: "42".into(),
            repo: "o/r".into(),
            base: "main".into(),
            head_ref: "pr-42".into(),
            remote: "origin".into(),
            ..Ctx::default()
        }
    }

    #[test]
    fn a_read_killed_by_a_signal_mid_wait_on_a_red_stops_with_no_enqueue() {
        let s = Script::new();
        s.on("hub-cases", 143, "", "");
        // ar-12648: the read before said red; a SIGTERM to hub-cases enqueued the PR.
        assert_eq!(
            read(&ctx(), true, 600, 30, "docs/x.md"),
            Err(Stop::Exit(fleet_base::EX_TEMPFAIL))
        );
        // A first read killed the same way is no unreadable ledger either.
        assert_eq!(
            read(&ctx(), false, 600, 30, "docs/x.md"),
            Err(Stop::Exit(fleet_base::EX_TEMPFAIL))
        );
        assert!(s.log().iter().all(|l| !l.contains("pr-queued-id")));
    }

    #[test]
    fn a_failed_read_after_a_red_keeps_the_red_and_a_first_one_enqueues() {
        let s = Script::new();
        s.on(
            "hub-cases",
            2,
            "",
            "hub-cases: reading the ledger: Permission denied",
        );
        assert_eq!(
            read(&ctx(), true, 600, 30, "docs/x.md"),
            Err(Stop::Exit(WAIT))
        );
        assert_eq!(
            read(&ctx(), true, 0, 30, "docs/x.md"),
            Err(Stop::Exit(fleet_base::EX_TEMPFAIL))
        );
        // Negative control: no read said red yet, so an unreadable ledger (a worker machine) holds nothing.
        assert_eq!(read(&ctx(), false, 600, 30, "docs/x.md"), Ok(()));
    }

    #[test]
    fn a_red_then_a_green_read_enqueues() {
        let s = Script::new();
        s.on("hub-cases", 1, RED, "").on("hub-cases", 0, "", "");
        assert_eq!(
            read(&ctx(), true, 600, 30, "docs/x.md"),
            Err(Stop::Exit(WAIT))
        );
        assert_eq!(read(&ctx(), true, 600, 30, "docs/x.md"), Ok(()));
        assert_eq!(
            s.log()[0],
            "hub-cases red-main --repo o/r --base main --head pr-42 --tip origin/main --files -"
        );
    }
}
