//! The P239 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the front, lib/core.sh,
//! lib/row-facts.sh, lib/sheet.sh, epics.sh and what is left of lib/adopt.sh and lib/hosts.sh.
//!
//! P239 puts the parts together: it owns the verbs the bash entry still runs, listed here, and the helpers
//! of `switch.rs` that no earlier part took. Signatures only; same conventions as the other part modules.

use super::switch::Pass;

/// lib/row-facts.sh:81 `cmd_candidates`, a verb the bash entry runs.
pub fn cmd_candidates(_p: &mut Pass) -> Result<i32, String> {
    todo!("P239 cmd_candidates")
}

/// lib/hosts.sh:200 `cmd_hosts`, a verb the bash entry runs.
pub fn cmd_hosts(_p: &mut Pass, _rest: &[&str]) -> Result<i32, String> {
    todo!("P239 cmd_hosts")
}

/// lib/row-facts.sh:97 `cmd_requested_stalled`, a verb the bash entry runs.
pub fn cmd_requested_stalled(_p: &mut Pass) -> Result<i32, String> {
    todo!("P239 cmd_requested_stalled")
}

/// lib/row-facts.sh:105 `cmd_row_state`, a verb the bash entry runs.
pub fn cmd_row_state(_p: &mut Pass, _rest: &[&str]) -> Result<i32, String> {
    todo!("P239 cmd_row_state")
}

/// lib/row-facts.sh:96 `cmd_sprint_stalled`, a verb the bash entry runs.
pub fn cmd_sprint_stalled(_p: &mut Pass) -> Result<i32, String> {
    todo!("P239 cmd_sprint_stalled")
}

/// lib/hosts.sh:248 `cmd_suggest`, a verb the bash entry runs.
pub fn cmd_suggest(_p: &mut Pass, _rest: &[&str]) -> Result<i32, String> {
    todo!("P239 cmd_suggest")
}
