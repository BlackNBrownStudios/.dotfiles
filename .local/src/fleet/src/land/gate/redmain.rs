//! The red-main hold on a merge-queue enqueue. On a queue base, main reads red when one test failed on the merge_group
//! runs of two PRs built on one base sha (hub-cases red-main, over the CI case ledger). Every entry enqueued then fails on
//! that test and cancels the entries behind it: on 2026-12-17 two red mains made all 17 failed queue runs of the day
//! (ar-10273). While a red reads that the PR's changed files do not fix (they name the test file or its subject) and the
//! PR's own pull_request run has not passed since the red began (hub-cases --head), the land does not enqueue. It reads
//! once and ends (run/handoff.rs `held_on_red`); dispatch reads the base again each pass and lands the PR once it is green
//! (dispatch/redhold.rs). A later pass of the test on that base or a newer one clears it, or, once `<remote>/<base>`
//! deleted or renamed its file, a later run of its tier with no file of that name (--tip). No hub-cases, an unreadable
//! ledger or unreadable files hold nothing (a worker machine has no ledger): a line says so and the land goes on. An
//! interrupted read is never a green main, though: one killed by a signal holds the PR as a red does (ar-12648).

use std::process::Command;

use super::ctx::{piped, Ctx};
use crate::land::plumb::lastline;

/// The question both sides ask of a base: the words a landing adds its PR to, and dispatch asks as they are.
pub fn ask<'a>(repo: &'a str, base: &'a str) -> [&'a str; 6] {
    ["hub-cases", "red-main", "--repo", repo, "--base", base]
}

/// What a read that holds nothing found.
#[derive(Debug, PartialEq, Eq)]
pub enum Main {
    /// Green, fixed by this PR, or unreadable: the PR enqueues.
    Open,
    /// Red, and the PR sits in its merge queue already: the landing goes on, and leaves it where it is.
    RedButQueued,
}

/// One read: Err says why the PR is not enqueued.
// gate: al-red-main
pub fn gate(c: &Ctx) -> Result<Main, String> {
    if !fleet_store::queue::writers::on_path("hub-cases") {
        return open("no hub-cases on this machine");
    }
    match c.files() {
        Ok(changed) => read(c, &changed),
        Err(e) => open(&format!("#{}'s changed files are unreadable ({e})", c.pr)),
    }
}

/// No red main could be read: the land goes on, with a line saying why.
fn open(why: &str) -> Result<Main, String> {
    eprintln!("red-main: {why}, so no red main is read; enqueueing");
    Ok(Main::Open)
}

/// The `hub-cases red-main` read of the base, the PR's CHANGED files on its stdin.
fn read(c: &Ctx, changed: &str) -> Result<Main, String> {
    let (pr, base) = (&c.pr, &c.base);
    let words = ask(c.nwo().unwrap_or(&c.repo), base);
    let mut cmd = Command::new(words[0]);
    cmd.args(&words[1..]);
    // A fork's branch name is not this repo's, so its pull_request runs are not looked up.
    if !c.cross {
        cmd.args(["--head", &c.head_ref]);
    }
    // git in this checkout names the test files the base deleted or renamed since a red began.
    cmd.args(["--tip", &c.onto()]);
    let (rc, out, err) = piped(cmd.args(["--files", "-"]), &format!("{changed}\n"));
    let why = match rc {
        0 => return Ok(Main::Open),
        1 => {
            eprintln!("{out}{err}");
            format!("{base} is red on the test above and #{pr} changes neither its file nor its subject, and its own run has not passed that test since, so it is not enqueued (it would fail the same way and cancel the entries behind it)")
        }
        rc if rc > 128 => format!("the ledger read was interrupted (hub-cases killed by signal {}), and an unread ledger is not a green {base}, so #{pr} is not enqueued", rc - 128),
        _ => {
            return open(&format!(
                "hub-cases red-main could not read the ledger ({})",
                lastline(if err.is_empty() { &out } else { &err })
            ))
        }
    };
    // A re-run of a PR already queued holds nothing: the entry is in, and "not enqueued" would be false.
    if rc == 1 && c.queued_id(base).is_ok_and(|id| !id.is_empty()) {
        println!("red-main: {base} reads red, but #{pr} is already in its merge queue, so nothing is held");
        return Ok(Main::RedButQueued);
    }
    Err(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    const RED: &str = "a.bats: x failed on the merge queue runs of #1, #2 built on d72bc04a";

    /// The read of the PR's merge queue entry, its id empty when the PR is not queued.
    const QUEUED_ID: &str = "pr-queued-id";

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
    fn a_red_holds_the_pr_after_one_read() {
        let s = Script::new();
        s.on("hub-cases", 1, RED, "").ok(QUEUED_ID, "");
        let why = read(&ctx(), "docs/x.md").unwrap_err();
        assert!(
            why.starts_with("main is red on the test above and #42 "),
            "{why}"
        );
        assert_eq!(s.count("hub-cases"), 1);
        assert_eq!(
            s.log()[0],
            "hub-cases red-main --repo o/r --base main --head pr-42 --tip origin/main --files -"
        );
        assert!(s.sleeps().is_empty());
    }

    #[test]
    fn a_red_leaves_a_queued_pr_in_its_place() {
        let s = Script::new();
        s.on("hub-cases", 1, RED, "").ok(QUEUED_ID, "MQE_1");
        assert_eq!(read(&ctx(), "docs/x.md"), Ok(Main::RedButQueued));
    }

    /// ar-12648: a SIGTERM to hub-cases enqueued the PR on a red main.
    #[test]
    fn a_read_killed_by_a_signal_holds_the_pr() {
        let s = Script::new();
        s.on("hub-cases", 143, "", "");
        let why = read(&ctx(), "docs/x.md").unwrap_err();
        assert!(why.contains("killed by signal 15"), "{why}");
    }

    #[test]
    fn a_green_base_and_an_unreadable_ledger_hold_nothing() {
        for (rc, err) in [
            (0, ""),
            (2, "hub-cases: reading the ledger: Permission denied"),
        ] {
            let s = Script::new();
            s.on("hub-cases", rc, "", err);
            assert_eq!(read(&ctx(), "docs/x.md"), Ok(Main::Open), "{rc}");
        }
    }
}
