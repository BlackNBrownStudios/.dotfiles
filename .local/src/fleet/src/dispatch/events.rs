//! `fleet-dispatch serve-events`: what the queue asked of dispatch since the last read (queue/events.rs, each
//! event once), run by a kick and by each timed pass (lib/pass.sh). A start is a queued item (an add the
//! human waits on), a pull the rows behind a row whose item closed ok. Each runs as its own
//! fleet-dispatch, as a hand start does: past the pace target, beside the others and beside a pass in its
//! start phase. A failed start leaves its item queued, and a failed pull its rows on the board, for a pass.

use super::sys::logline;
use crate::queue::events::{taken, Ask};
use std::process::{Child, Command, Stdio};

/// This tool started with `args`, its output this one's.
fn own(args: &[&str]) -> std::io::Result<Child> {
    let mut cmd = Command::new(fleet_base::checkout::own_exe()?);
    fleet_base::spawn(cmd.args(args).stdin(Stdio::null()))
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
    let asks = match taken() {
        Ok(asks) => asks,
        Err(rc) => {
            fleet_base::call::say(
                "fleet-dispatch",
                "the queue's events could not be read, so a start or pull it asked for waits for a pass",
            );
            return rc;
        }
    };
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
    0
}
