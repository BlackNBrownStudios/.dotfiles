//! `fleet-dispatch serve-events`: what the queue asked of dispatch since the last read (queue/events.rs, each
//! event once), run by a kick and by each timed pass (lib/pass.sh). A start is a queued item (an add the
//! human waits on), a pull the rows behind a row whose item closed ok. Each runs as its own
//! fleet-dispatch, as a hand start does: past the pace target, and beside a pass in its start phase. A
//! failed start leaves its item queued, and a failed pull its rows on the board, for a pass. Under the
//! dispatch hold a start is dropped, its item queued; a pull still queues its rows.

use super::sys::logline;
use crate::queue::events::{read, taken, Ask};
use std::process::{Command, Stdio};

/// This tool with `args`, its output this one's: the exit, 127 when it could not run.
fn own(args: &[&str]) -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        return 127;
    };
    crate::status(Command::new(exe).args(args).stdin(Stdio::null()))
        .map_or(127, |s| s.code().unwrap_or(1))
}

fn serve(ask: &Ask) {
    let (args, what, left) = match ask {
        Ask::Start(slug) if super::verbs::is_held("dispatch") => {
            return logline(&format!(
                "start of {slug} asked under the dispatch hold: it stays queued"
            ));
        }
        Ask::Start(slug) => (
            vec!["start", "--item", slug],
            format!("start of {slug}"),
            "a pass starts it if it is still queued",
        ),
        Ask::Pull { id, queue_only } => {
            let mut args = vec!["pull-after"];
            if *queue_only {
                args.push("--queue-only");
            }
            args.push(id);
            (
                args,
                format!("pull-after {id}"),
                "a pass promotes the rows after it",
            )
        }
    };
    let rc = own(&args);
    if rc != 0 {
        logline(&format!("{what} asked by agent-queue exited {rc}: {left}"));
    }
}

pub fn verb(_: &[String]) -> i32 {
    match taken() {
        Ok(asks) => {
            asks.iter().filter_map(|t| read(t)).for_each(|a| serve(&a));
            0
        }
        Err(rc) => {
            crate::call::say(
                "fleet-dispatch",
                "the queue's events could not be read, so a start or pull it asked for waits for a pass",
            );
            rc
        }
    }
}
