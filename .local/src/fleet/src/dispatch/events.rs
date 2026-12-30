//! `fleet-dispatch serve-events`: what the queue asked of dispatch since the last read (queue/events.rs, each
//! event once), run by fleet-dispatch-events.path on each write to the queue's events dir, and by each timed
//! pass as the resync (lib/pass.sh). It reads again once its runs end, until a read finds none: the .path
//! (PathChanged=, an edge) drops a write that lands while this runs. A start is a queued item (an add the
//! human waits on), a pull the rows behind a row whose item closed ok. Each runs as its own
//! fleet-dispatch, as a hand start does: beside the others and beside a pass in its
//! start phase, with the host check a hand start gets. A start names its origin `run`: the human may have asked
//! for the work, but no human opened the session, and origin `hand` lends one their trust (caller.rs). A failed start leaves its item queued, and a failed pull its rows on the board, for a pass.

use super::sys::logline;
use crate::queue::events::{taken, Ask};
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

pub fn verb(_: &[String]) -> i32 {
    loop {
        let asks = match taken() {
            Ok(asks) if asks.is_empty() => return 0,
            Ok(asks) => asks,
            Err(rc) => {
                fleet_base::call::say(
                    "fleet-dispatch",
                    "the queue's events could not be read, so a start or pull it asked for waits for a pass",
                );
                return rc;
            }
        };
        serve(&asks);
    }
}

/// Each ask run as its own fleet-dispatch, all at once, waited for; a failure is logged and left to a pass.
fn serve(asks: &[Ask]) {
    let runs: Vec<_> = asks.iter().map(|a| (args(a), own(&args(a).0))).collect();
    for ((args, left), child) in runs {
        let end = child.and_then(|mut c| c.wait());
        if !end.as_ref().is_ok_and(|s| s.success()) {
            let end = end.map_or_else(|e| e.to_string(), |s| s.to_string());
            logline(&format!(
                "{} asked by agent-queue failed ({end}): {left}",
                args.join(" ")
            ));
        }
    }
}
