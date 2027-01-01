//! The overlay gate's wait for the base tip's CI build. The gate runs CI's agent-core and builds none, so a tip whose
//! tests.yml run has not ended refused the landing, and the session filed a question to the human that only waited on
//! that run (5 landings, 2026-12-17 to 12-31). The landing waits for the run as it waits for its own checks: a paced
//! read, and past HANDOFF_AFTER the hand-off.

use super::{Gate, Land};
use crate::land::gate::ctx::{cut, git, Ctx};
use crate::land::gate::overlay;

impl Land {
    /// The overlay gate, run again once the base tip it refused on is built. The refusal stands when no run is building
    /// that tip, or one is not done within the checks wait.
    pub(super) fn overlay_gate(&mut self) -> Gate {
        self.gate_built(overlay::gate_or_tip)
    }

    fn gate_built(&mut self, gate: impl Fn(&Ctx) -> (Gate, Option<String>)) -> Gate {
        let deadline = self.secs() + self.k.wait_timeout;
        loop {
            let (got, tip) = gate(&self.c);
            let Some(tip) = tip.filter(|_| got.is_err() && self.secs() < deadline) else {
                return got;
            };
            println!(
                "overlay: #{} waits for the tests.yml run that builds {}'s tip {}, a read per {}s",
                self.c.pr,
                self.c.onto(),
                cut(&tip),
                self.k.pending_poll
            );
            self.tip_wait(&tip, deadline)?;
        }
    }

    /// Wait until the run on TIP kept its build or ended, the base moved on to a tip with a build of its own, or DEADLINE.
    fn tip_wait(&mut self, tip: &str, deadline: u64) -> Gate {
        while self.secs() < deadline {
            self.wait_handoff("base build")?;
            // A run sends no event an unattended landing can wait on.
            self.nap(self.k.pending_poll);
            if self.c.fetch(".", &[&self.c.remote]).is_ok()
                && git(&["rev-parse", &self.c.onto()]).is_ok_and(|now| now != tip)
            {
                return Ok(());
            }
            match overlay::tip_built(&self.c, tip) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(e) => println!(
                    "overlay: reading the run on {} failed ({e}), reading again",
                    cut(tip)
                ),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::gate::{die, Stop};
    use crate::land::run::handoff::HANDED_OFF;
    use crate::land::run::tests::{checkout, scripted, HANDED, HANDOFF};
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    const TIP: &str = "aaaaaaaaaaaaaaaa";
    const RUNS: &str = "tests.yml/runs?branch=main&head_sha=aaaaaaaaaaaaaaaa";

    const KEPT: &str = "runs/31/artifacts";

    fn run(status: &str) -> String {
        format!(
            r#"{{"workflow_runs":[{{"id":31,"event":"merge_group","status":"{status}","conclusion":null}}]}}"#
        )
    }

    /// The gate refuses on TIP, whose run is building, until its Nth run, which passes.
    fn passes_at(n: u32, ran: &Cell<u32>) -> impl Fn(&Ctx) -> (Gate, Option<String>) + '_ {
        move |_| {
            ran.set(ran.get() + 1);
            if ran.get() >= n {
                (Ok(()), None)
            } else {
                (die("no build"), Some(TIP.into()))
            }
        }
    }

    #[test]
    fn a_base_tip_still_building_is_waited_for_and_the_gate_runs_again_once_its_run_ends() {
        let s = checkout();
        s.ok("agent-core forge fetch", "")
            .ok("git rev-parse origin/main", TIP)
            .ok(RUNS, &run("in_progress"))
            .ok(RUNS, &run("completed"))
            .ok(KEPT, "");
        let ran = Cell::new(0);
        assert_eq!(scripted(&s, "").gate_built(passes_at(2, &ran)), Ok(()));
        // The gate clones two trees, so a read of a run still going never runs it.
        assert_eq!((ran.get(), s.count(RUNS)), (2, 2));
    }

    #[test]
    fn a_run_that_kept_its_build_is_not_waited_out() {
        // The job that uploads fleet-bin ends long before the run's suites do.
        let s = checkout();
        s.ok("agent-core forge fetch", "")
            .ok("git rev-parse origin/main", TIP)
            .ok(RUNS, &run("in_progress"))
            .ok(KEPT, "")
            .ok(KEPT, "5");
        let ran = Cell::new(0);
        assert_eq!(scripted(&s, "").gate_built(passes_at(2, &ran)), Ok(()));
        assert_eq!((ran.get(), s.count(RUNS), s.count(KEPT)), (2, 2, 2));
    }

    #[test]
    fn a_partial_or_failing_landing_is_not_armed_to_hand_off() {
        let s = checkout();
        s.env("AGENT_QUEUE_ITEM", "ship");
        let mut l = scripted(&s, "");
        (l.c.item, l.k.handoff_after) = ("ship".into(), 1);
        assert!(l.handoff_armed());
        l.c.partial = true;
        assert!(!l.handoff_armed());
        (l.c.partial, l.c.verdict) = (false, "fail".into());
        assert!(!l.handoff_armed());
    }

    #[test]
    fn a_base_that_moved_on_runs_the_gate_on_its_new_tip_though_the_old_run_never_ended() {
        let s = checkout();
        s.ok("agent-core forge fetch", "")
            .ok("git rev-parse origin/main", "bbbbbbbbbbbbbbbb");
        let ran = Cell::new(0);
        assert_eq!(scripted(&s, "").gate_built(passes_at(2, &ran)), Ok(()));
        assert_eq!(s.count(RUNS), 0);
    }

    #[test]
    fn a_refusal_with_no_run_building_or_past_the_wait_stands() {
        let s = checkout();
        let mut l = scripted(&s, "");
        // NEGATIVE CONTROL: a red the PR causes is no wait.
        assert_eq!(l.gate_built(|_| (die("red"), None)), die("red"));
        l.k.wait_timeout = 0;
        let ran = Cell::new(0);
        assert_eq!(l.gate_built(passes_at(2, &ran)), die("no build"));
        assert_eq!(s.count(RUNS), 0);
    }

    #[test]
    fn a_wait_past_handoff_after_hands_the_item_off_awaiting_the_pr() {
        let (s, store) = (checkout(), Scratch::new("build-wait-store"));
        s.env("AGENT_STORE_DIR", &store.0.display().to_string())
            .env("AGENT_QUEUE_ITEM", "ship")
            .ok(HANDOFF, HANDED);
        let mut l = scripted(&s, "");
        (l.c.item, l.c.pr_ref) = ("ship".into(), "o/r#42".into());
        l.k.handoff_after = 1;
        l.t0 = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        let ran = Cell::new(0);
        assert_eq!(
            l.gate_built(passes_at(2, &ran)),
            Err(Stop::Exit(HANDED_OFF))
        );
        let note = std::fs::read_to_string(store.0.join("handoffs/ship-land-o-r-42.md")).unwrap();
        assert!(note.contains("waiting on its base build"), "{note}");
    }
}
