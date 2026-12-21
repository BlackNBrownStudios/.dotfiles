//! fleet-dispatch's native verbs. The front (bin/fleet-dispatch.rs) runs one after its skew check;
//! adopt-prs and validate (adopt.rs, validate.rs) load what their bash did from the dispatch conf
//! (conf.rs); kit and hosts are P221's (worker.rs, hosts.rs).

use crate::front::Verb;

pub const VERBS: &[(&str, Verb)] = &[
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::validate::verb),
    // kit, which a fleet worker answers for the dispatching machine (worker), and hosts, whose
    // read of the last probe's snapshot is native and whose live read is the bash entry's.
    ("kit", crate::dispatch::worker::kit),
    ("hosts", crate::dispatch::hosts::verb),
];
