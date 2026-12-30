//! The P239 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): the front, lib/core.sh,
//! lib/row-facts.sh, lib/sheet.sh, epics.sh and what is left of lib/adopt.sh and lib/hosts.sh.
//!
//! P239 puts the parts together: it owns the verbs the bash entry still runs, listed here, and the helpers
//! of `switch.rs` that no earlier part took. Signatures only; same conventions as the other part modules.

use super::switch::{stub, Pass};

stub! {
/// lib/row-facts.sh:81 `cmd_candidates`, a verb the bash entry runs.
"P239" cmd_candidates(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:200 `cmd_hosts`, a verb the bash entry runs.
"P239" cmd_hosts(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:97 `cmd_requested_stalled`, a verb the bash entry runs.
"P239" cmd_requested_stalled(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:105 `cmd_row_state`, a verb the bash entry runs.
"P239" cmd_row_state(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:96 `cmd_sprint_stalled`, a verb the bash entry runs.
"P239" cmd_sprint_stalled(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:248 `cmd_suggest`, a verb the bash entry runs.
"P239" cmd_suggest(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }
