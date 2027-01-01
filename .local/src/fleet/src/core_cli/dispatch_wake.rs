//! `agent-core dispatch-wake <verb>`: the dispatch wake signal ([`fleet_store::wake_signal`]) for what is not this crate:
//! schedules-sync, the kick and events units, and another machine over fleet-host-run.
//!
//! - `wake WHY...`: wake a kick; `green WHY...` for a PR whose head turned green
//! - `worker WORKER NS WHY...`: on the lease holder, wake once for a worker's event at NS
//! - `rewake`: the kick unit's ExecStopPost
//! - `events-mark`, `events-rewake`: the events unit's ExecStartPre and ExecStopPost
//! - `release-push HOLDER STORE`: the unit a lifted hold starts (1 when the release did not reach HOLDER)
//!
//! Each but release-push exits 0 whatever happened: a wake not written is read by the next timed pass.

use super::usage;
use fleet_store::wake_signal as signal;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["wake", why @ ..] if !why.is_empty() => signal::wake(&why.join(" ")),
        ["green", why @ ..] if !why.is_empty() => signal::wake_green(&why.join(" ")),
        ["worker", worker, ns, why @ ..] if !why.is_empty() => match ns.parse() {
            Ok(ns) => signal::wake_worker(worker, ns, &why.join(" ")),
            Err(_) => return usage("dispatch-wake: worker: NS is no whole number"),
        },
        ["rewake"] => signal::rewake(),
        ["events-mark"] => signal::events_mark(),
        ["events-rewake"] => signal::events_rewake(),
        ["release-push", holder, store] => return signal::release_push(holder, store),
        _ => {
            return usage(
                "dispatch-wake: wake|green WHY | worker WORKER NS WHY | rewake | events-mark | events-rewake | release-push HOLDER STORE",
            )
        }
    }
    0
}
