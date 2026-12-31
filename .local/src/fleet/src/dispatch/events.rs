//! `fleet-dispatch serve-events`: what the queue asked of dispatch since the last read (queue/events.rs, each
//! event once), run by fleet-dispatch-events.path on each write to the queue's events dir, and by each timed
//! pass as the resync (lib/pass.sh). It reads again once its runs end, until a read finds none: the .path
//! (PathChanged=, an edge) drops a write that lands while this runs. A start is a queued item (an add the
//! human waits on), a pull the rows behind a row whose item closed ok. Each runs as its own
//! fleet-dispatch, as a hand start does: beside the others and beside a pass in its
//! start phase, with the host check a hand start gets. A start names its origin `run`: the human may have asked
//! for the work, but no human opened the session, and origin `hand` lends one their trust (caller.rs). A failed start leaves its item queued, and a failed pull its rows on the board, for a pass.

use super::sys::logline;
use fleet_store::queue::events::{taken, Ask};
use std::process::{Child, Command, Stdio};

/// This tool started with `args`, its output this one's.
fn own(args: &[&str]) -> std::io::Result<Child> {
    let mut cmd = Command::new(fleet_base::checkout::own_exe()?);
    fleet_base::spawn(
        cmd.args(args)
            .env("START_ORIGIN", "run")
            .stdin(Stdio::null()),
    )
}

/// What `ask` runs, and where a failure leaves it.
fn args(ask: &Ask) -> (Vec<&str>, &'static str) {
    match ask {
        Ask::Start(slug) => (
            vec!["start", "--item", slug],
            "a pass starts it if it is still queued",
        ),
        Ask::Pull { id, queue_only } => {
            let mut args = vec!["pull-after", id];
            if *queue_only {
                args.insert(1, "--queue-only");
            }
            (args, "a pass promotes the rows after it")
        }
    }
}

/// The agentctl unit that runs this verb off the queue's events dir; the timed pass calls it too, and
/// its outcome is the pass's own.
const UNIT: &str = "fleet-dispatch-events";

pub fn verb(_: &[String]) -> i32 {
    let env = fleet_store::proof::Env::from_env();
    let (mut served, mut failed) = (0, 0);
    loop {
        let asks = match taken() {
            Ok(asks) if asks.is_empty() => {
                publish(&env, served, failed);
                return 0;
            }
            Ok(asks) => asks,
            Err(rc) => {
                publish(&env, served, usize::MAX);
                fleet_base::call::say(
                    "fleet-dispatch",
                    "the queue's events could not be read, so a start or pull it asked for waits for a pass",
                );
                return rc;
            }
        };
        served += asks.len();
        failed += serve(&asks);
    }
}

/// The unit's outcome: WORKED with the count of asks served, NOOP on an empty read, FAILED when an ask failed or the read did, so a run that
/// ends without one is not read as STALLED; any other caller (a timed pass, a hand run) publishes nothing.
fn publish(env: &fleet_store::proof::Env, served: usize, failed: usize) {
    if env.name != UNIT {
        return;
    }
    let (verdict, words) = match (served, failed) {
        (_, usize::MAX) => ("FAILED", "the queue's events could not be read".to_string()),
        (_, f) if f > 0 => (
            "FAILED",
            format!("{f} of {served} ask(s) failed, left to a pass"),
        ),
        (0, _) => ("NOOP", "no ask waiting".to_string()),
        (n, _) => ("WORKED", format!("served {n} ask(s)")),
    };
    fleet_store::proof::outcome(env, UNIT, verdict, &words, &[]);
}

/// Each ask run as its own fleet-dispatch, all at once, waited for; a failure is logged, counted and left to a pass.
fn serve(asks: &[Ask]) -> usize {
    let mut failed = 0;
    let runs: Vec<_> = asks.iter().map(|a| (args(a), own(&args(a).0))).collect();
    for ((args, left), child) in runs {
        let end = child.and_then(|mut c| c.wait());
        if !end.as_ref().is_ok_and(|s| s.success()) {
            failed += 1;
            let end = end.map_or_else(|e| e.to_string(), |s| s.to_string());
            logline(&format!(
                "{} asked by agent-queue failed ({end}): {left}",
                args.join(" ")
            ));
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use fleet_store::proof::Env;

    fn env(s: &Scratch, name: &str) -> Env {
        Env {
            state_dir: s.0.join("state"),
            ask_root: s.0.join("asks"),
            name: name.into(),
            ..Env::default()
        }
    }

    fn last(e: &Env) -> String {
        std::fs::read_to_string(e.dir(UNIT).join("last-outcome")).unwrap_or_default()
    }

    #[test]
    fn an_empty_read_is_noop() {
        let s = Scratch::new("events-noop");
        let e = env(&s, UNIT);
        publish(&e, 0, 0);
        assert_eq!(last(&e).trim(), "NOOP");
    }

    #[test]
    fn a_served_ask_is_worked() {
        let s = Scratch::new("events-worked");
        let e = env(&s, UNIT);
        publish(&e, 2, 0);
        assert_eq!(last(&e).trim(), "WORKED");
    }

    #[test]
    fn a_failed_ask_or_read_is_failed() {
        let s = Scratch::new("events-failed");
        let e = env(&s, UNIT);
        publish(&e, 2, 1);
        assert_eq!(last(&e).trim(), "FAILED");
        publish(&e, 2, 0);
        publish(&e, 0, usize::MAX);
        assert_eq!(last(&e).trim(), "FAILED");
    }

    #[test]
    fn a_timed_pass_or_hand_run_publishes_nothing() {
        let s = Scratch::new("events-other");
        for name in ["fleet-dispatch", ""] {
            let e = env(&s, name);
            publish(&e, 3, 0);
            assert_eq!(last(&e), "", "name {name:?}");
            assert!(!s.0.join("state").exists(), "name {name:?}");
        }
    }
}
