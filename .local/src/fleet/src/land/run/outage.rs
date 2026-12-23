//! GitHub's outages: the wait of a land whose head has no checks while an incident is open, and `--outage`, whose gate,
//! worker run and record are the outage ops (`crate::land::outage`, which keeps each one's why); the fetches, the
//! head's own runs and the item are here.

use super::base::Up;
use super::checks::Wait;
use super::{Gate, Land};
use crate::land::gate::ctx::{git, last};
use crate::land::gate::fail;

/// What a land knows of an outage.
#[derive(Default)]
pub(super) struct Outage {
    /// The incident the land waits on now, "" for none, and when its first wait began.
    pub open: String,
    t0: Option<u64>,
    /// `--outage`: what its gate read and its worker run did.
    files: String,
    inc: String,
    tests: String,
    worker: String,
    /// The Outage-land line of the body, which a merge past the gate leaves.
    pub line: String,
}

/// The first line, and the rest.
fn split(text: &str) -> (String, String) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    (first.to_string(), rest.to_string())
}

impl Land {
    /// Wait out a GitHub incident on a head with no checks. False when there is none to wait for; true when the reads
    /// start again, after a wait or, once it is over, after the head's CI is re-triggered.
    pub(super) fn outage_wait(&mut self, w: &mut Wait) -> Gate<bool> {
        if !self.c.fj.is_empty() || !self.has_workflows(&[".github/workflows"]) {
            return Ok(false);
        }
        // An error is no answer: neither an ok nor an incident row was read.
        let inc = match self.c.op("outage-incident", &[], &[]) {
            Err(_) if self.outage.open.is_empty() => return Ok(false),
            Err(_) => self.outage.open.clone(),
            Ok(none) if none.is_empty() => {
                if self.outage.open.is_empty() {
                    return Ok(false);
                }
                let m = (self.secs() - self.outage.t0.unwrap_or_default()) / 60;
                let was = std::mem::take(&mut self.outage.open);
                println!("outage: over ({was}), after {m}m; the head still has no checks, so CI is re-triggered");
                w.tries = 0;
                return self.outage_retrigger().map(|()| true);
            }
            Ok(inc) => inc,
        };
        let now = self.secs();
        let t0 = *self.outage.t0.get_or_insert(now);
        let max = self.k.outage_wait;
        if now - t0 >= max {
            let (pr, head) = (&self.c.pr, self.short());
            // gate: none
            return fail("checks", format!("outage: GitHub: {inc}, still open after {max}s with no checks on the head {head}: re-run once githubstatus.com reads it resolved; or the human, from their own session, runs agent-land {pr} --outage, which tests the pick on a fleet worker and merges past the gate"));
        }
        if inc != self.outage.open {
            println!("outage: GitHub: {inc}; no checks on the head, so the land waits for GitHub to recover (up to {max}s, a read per {}s)", self.k.queued_poll);
        }
        self.outage.open = inc;
        self.nap(self.k.queued_poll);
        Ok(true)
    }

    /// GitHub never replays a pull_request event it dropped in an outage, so the head gets a new one: the merge-up push
    /// when the base moved in a way its rules merge up for, else a close and reopen of the PR.
    fn outage_retrigger(&mut self) -> Gate {
        if self.catch_up(Up::Before)? {
            println!("outage: the merge-up push starts the head's run");
            return Ok(());
        }
        let got = self.c.op_ran("pr-reopen", &[], &[]);
        if got.rc != 0 {
            // gate: none
            return fail("checks", got.out.trim_end());
        }
        println!(
            "outage: closed and reopened #{}, which starts the head's run",
            self.c.pr
        );
        Ok(())
    }

    /// An outage op's answer, or its why as STEP's cause.
    fn outage_op(&self, step: &'static str, op: &str, args: &[&str]) -> Gate<String> {
        let got = self.queue_op(op, args);
        let out = got.out.trim_end_matches('\n');
        if got.rc == 0 {
            return Ok(out.to_string());
        }
        // gate: none
        fail(
            step,
            if out.is_empty() {
                last(&got)
            } else {
                out.to_string()
            },
        )
    }

    /// `--outage`'s gate: an open incident, on a GitHub head whose own checks it holds up.
    pub(super) fn outage_gate(&mut self) -> Gate {
        let pr = self.c.pr.clone();
        if !self.c.fj.is_empty() {
            // gate: none
            return fail(
                "outage",
                format!("#{pr} is on Forgejo; --outage stands in for GitHub Actions only"),
            );
        }
        if !self.has_workflows(&super::WORKFLOWS) {
            // gate: none
            return fail("outage", format!("the head has no workflow, so no GitHub check gates it and an outage holds nothing up: agent-land {pr} without --outage"));
        }
        let remote = self.c.remote.clone();
        // gate: none
        self.c
            .fetch(".", &[&remote])
            .or_else(|e| fail("outage", format!("git fetch {remote}: {e}")))?;
        // gate: none
        let runs = self
            .head_open_runs()
            .or_else(|e| fail("outage", format!("reading the head's runs: {e}")))?;
        let args = [
            "--remote",
            &remote,
            "--head-ref",
            &self.c.head_ref,
            "--open-runs",
            &runs.to_string(),
        ];
        let out = self.outage_op("outage", "outage-gate", &args)?;
        (self.outage.files, self.outage.inc) = split(&out);
        println!("outage: GitHub: {}", self.outage.inc);
        Ok(())
    }

    /// In place of the checks. The worker tests the head merged into the base fetched here, so a base that moved during
    /// the run refuses.
    pub(super) fn outage_run(&mut self) -> Gate {
        const STEP: &str = "outage-run";
        let (onto, remote) = (self.c.onto(), self.c.remote.clone());
        let tip = || git(&["rev-parse", &onto]);
        // gate: none
        let bsha = tip().or_else(|_| fail(STEP, format!("git rev-parse {onto} failed")))?;
        let args = [
            "--head",
            &self.here(),
            "--base-sha",
            &bsha,
            "--files",
            &self.outage.files,
        ];
        let out = self.outage_op(STEP, "outage-run", &args)?;
        (self.outage.tests, self.outage.worker) = split(&out);
        let tests = if self.outage.tests.is_empty() {
            "?"
        } else {
            &self.outage.tests
        };
        println!(
            "outage: green on {}: lint and {tests} tests",
            self.outage.worker
        );
        // gate: none
        self.c
            .fetch(".", &[&remote])
            .or_else(|e| fail(STEP, format!("git fetch {remote} after the run: {e}")))?;
        if tip().is_ok_and(|now| now == bsha) {
            return Ok(());
        }
        let at = &bsha[..bsha.len().min(12)];
        // gate: none
        fail(STEP, format!("{onto} moved past {at} during the run, so the merge it tested is not the one GitHub would make: agent-land {} --outage again", self.c.pr))
    }

    pub(super) fn outage_note(&mut self) -> Gate {
        let o = &self.outage;
        let args = [
            "--incident",
            &o.inc,
            "--worker",
            &o.worker,
            "--tests",
            &o.tests,
        ];
        self.outage.line = self.outage_op("outage-run", "outage-note", &args)?;
        println!("outage: {}", self.outage.line);
        Ok(())
    }

    /// The step that runs the workflow the merge went past: its slug, tags, label, title and detail.
    pub(super) fn outage_steps(&self, merged: &str) -> Vec<String> {
        let got = self.queue_op(
            "outage-record",
            &["--merged", merged, "--line", &self.outage.line],
        );
        eprint!("{}", got.err);
        got.out.lines().map(str::to_string).collect()
    }
}
