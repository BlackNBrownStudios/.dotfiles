//! Where a read of the passes' numbers is answered: this machine, or one hop away on the fleet lease
//! holder. They count what the holder's passes wrote; this machine's copy is its last tenure's, so
//! off the holder it read days-old numbers as current (2026-12-07, ar-7982).

use super::{sys, worker};
use crate::ask::sys::{run, Opt};
use crate::call::{emit, say};
use crate::hosts;

fn lease() -> String {
    worker::setting("FLEET_LEASE", || "fleet-lease".into())
}

/// This machine is where the read is answered: a hop's own call, or the fleet lease is not held by
/// another (`fleet-lease held` says 1 only then). With no holder known it is answered here, as no
/// machine has fresher numbers.
pub(super) fn reads_here() -> bool {
    sys::var("FLEET_DISPATCH_HOP").is_some() || run(&[&lease(), "held"], &Opt::silent()).code != 1
}

/// `fleet-host-run`, the one ssh path to a worker: the checkout's own, else the one on PATH.
pub(super) fn host_run() -> String {
    crate::front::local()
        .map(|l| l.join("bin/fleet-host-run").display().to_string())
        .unwrap_or_else(|_| "fleet-host-run".to_string())
}

/// Run `verb` on the fleet lease holder and answer with its output and exit. Exit 2 when no other
/// holder is known, and when ssh to it fails, with an `unreadable:` line on stdout that names the
/// cause: a one-way worker logs in to no peer, so its hop always fails (2026-12-11, #5620).
pub(super) fn holder_hop(verb: &str, args: &[String]) -> i32 {
    let holder = sys::read(&[&lease(), "holder"], None);
    let host = holder.out.trim();
    if !holder.ok() || host.is_empty() || host == hosts::this_host() {
        say(sys::TOOL, &format!("{verb}: no fleet lease holder known (fleet-lease status), so its numbers cannot be read"));
        return 2;
    }
    let bin = host_run();
    let mut words = vec![&*bin, host, "env", "FLEET_DISPATCH_HOP=1", sys::TOOL, verb];
    words.extend(args.iter().map(String::as_str));
    // Twice the caller's deadline (0 is none): the holder's verb ends its own worker calls by one,
    // so a wedged worker there reads as that worker, never as the holder.
    let deadline = sys::var("FLEET_SSH_DEADLINE").and_then(|d| d.parse::<u64>().ok());
    let deadline = (deadline.unwrap_or(0) * 2).to_string();
    let opt = Opt {
        capture_err: true,
        env: &[("FLEET_SSH_DEADLINE", &deadline)],
        ..Opt::default()
    };
    let r = run(&words, &opt);
    print!("{}", r.out);
    eprint!("{}", r.err);
    if r.code != 255 {
        return r.code;
    }
    let group = hosts::Cfg::from_env().group;
    let (why, _) = hosts::ssh_why(host, &r.err, &group, hosts::agent_state);
    emit(format!(
        "unreadable: {verb} answers on the fleet lease holder, and {why} (rc 255)"
    ));
    2
}
