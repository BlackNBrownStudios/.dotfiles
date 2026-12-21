//! fleet-dispatch's native verbs. The front (bin/fleet-dispatch.rs) runs one after its skew check;
//! adopt-prs and validate (adopt.rs, validate.rs) load what their bash did from the dispatch conf
//! (conf.rs); kit and hosts are P221's (worker.rs, hosts.rs); the ladder verbs are P220's (ladder.rs,
//! canary.rs, runend.rs, rollup_pass.rs, direct.rs).

use crate::front::Verb;

pub const VERBS: &[(&str, Verb)] = &[
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::validate::verb),
    // kit, which a fleet worker answers for the dispatching machine (worker), and hosts, whose
    // read of the last probe's snapshot is native and whose live read is the bash entry's.
    ("kit", crate::dispatch::worker::kit),
    ("hosts", crate::dispatch::hosts::verb),
    (
        "provider-holds",
        crate::dispatch::ladder::provider_holds_verb,
    ),
    ("run-log", crate::dispatch::ladder::run_log_verb),
    ("run-result", crate::dispatch::ladder::run_result_verb),
    ("canary-close", crate::dispatch::canary::canary_close_verb),
    ("item-end", crate::dispatch::runend::item_end_verb),
    ("record-end", crate::dispatch::runend::record_end_verb),
    ("rollup", crate::dispatch::rollup_pass::rollup_verb),
    ("direct-land", crate::dispatch::direct::direct_land_verb),
];
