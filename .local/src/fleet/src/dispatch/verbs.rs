//! fleet-dispatch's native verbs. The front (bin/fleet-dispatch.rs) runs one after its skew check;
//! each loads what its bash did from the dispatch conf (conf.rs). adopt-prs and validate own PRs
//! and landings, so their Rust lives in `land` (adopt.rs, validate.rs).

use crate::front::Verb;

pub const VERBS: &[(&str, Verb)] = &[
    ("adopt-prs", crate::dispatch::adopt::verb),
    ("validate", crate::dispatch::validate::verb),
];
