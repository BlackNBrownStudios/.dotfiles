//! The shared base of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the pass state the bash
//! kept in globals, and the small helpers more than one part calls. Each helper's implementer is the first part
//! (plan order P290, P231, P235, P237, P238, then P239) that calls it; the others call that part's commit on the
//! branch after `git pull --rebase`. P239 deletes the bash each stands for (lib/core.sh and the rest).

use crate::json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// One part's signature, its body a `todo!` naming the part until it ports the bash. The arguments are
/// underscored so the stub is warning-free; the part drops the underscore as it uses one. The doc line
/// above an invocation is an attribute the macro hands to the function.
macro_rules! stub {
    ($(#[$meta:meta])* $part:literal $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty) => {
        $(#[$meta])*
        #[allow(clippy::too_many_arguments, reason = "a stub carries the bash function its part ports")]
        pub fn $name($($arg: $ty),*) -> $ret {
            todo!(concat!($part, " ", stringify!($name)))
        }
    };
}
pub(crate) use stub;

/// What one pass or reap holds between its steps: the bash's globals, passed in so a part never reads
/// a global of another. A part adds the field it needs in its own commit.
#[derive(Default)]
pub struct Pass {
    /// $DIR, the pass's state directory (lib/core.sh).
    pub dir: PathBuf,
    /// $DRY=1: a dry run, which writes nothing.
    pub dry: bool,
    /// $FLEET_HOST: this machine's name when it is a worker, else empty.
    pub fleet_host: String,
    /// REAP_ITEM: each item's `agent-queue show --json`, read once a reap (reap_item).
    pub reap_item: HashMap<String, Value>,
    /// REAP_HOST: each host's host-lost answer, read once a reap (host_lost).
    pub reap_host: HashMap<String, String>,
    /// $REAP_BY: AGENT_QUEUE_BY for the moves a reap makes (reap_move).
    pub reap_by: String,
    /// GATE_ST and GATE_WHY: each gate tag's state and why, read once a pass (load_gates).
    pub gate_st: HashMap<String, String>,
    pub gate_why: HashMap<String, String>,
    /// GATES_FAILED: why the gates could not be read, so no board row starts this pass.
    pub gates_failed: String,
}

stub! {
/// lib/core.sh:110 `dispatch_event`; implemented by P290; called by P290, P238.
"P290" dispatch_event(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/core.sh:303 `item_state`; implemented by P290; called by P290, P231, P237.
"P290" item_state(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:312 `reap_item`; implemented by P290; called by P290, P231.
"P290" reap_item(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:45 `with_roster`; implemented by P290; called by P290, P231, P237.
"P290" with_roster(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/row-facts.sh:22 `load_gates`; implemented by P231; called by P231, P235, P237, P238.
"P231" load_gates(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:254 `rows`; implemented by P231; called by P231, P235, P237, P238.
"P231" rows(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:203 `start_session`; implemented by P235; called by P235, P237.
"P235" start_session(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:47 `walk_env`; implemented by P235; called by P235, P238.
"P235" walk_env(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/hosts.sh:70 `host_free`; implemented by P237; called by P237, P238.
"P237" host_free(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/hosts.sh:40 `probed_workers`; implemented by P237; called by P237, P238.
"P237" probed_workers(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/core.sh:460 `runnable`; implemented by P237; called by P237, P238.
"P237" runnable(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/adopt.sh:109 `unpark_pr_waits`; implemented by P237; called by P237, P238.
"P237" unpark_pr_waits(_pass: &mut Pass) -> Result<i32, String> }
