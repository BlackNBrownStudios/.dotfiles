//! The P290 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/settle.sh (the settle half), own_first_open from lib/adopt.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};

stub! {
/// lib/settle.sh:79 `ask_show`; called by P231 (repose_ask, settle_answered_gates).
"P290" ask_show(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/settle.sh:104 `claude_gone`; called by P231 (reap_once).
"P290" claude_gone(_pass: &mut Pass, _server: &str, _sess: &str, _agent: &str, _started: &str, _sids: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:614 `fleet_paused`; called by P239 (land_gate).
"P290" fleet_paused(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/settle.sh:228 `host_item_gone`; called by P231 (reap_once).
"P290" host_item_gone(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _arg6: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:261 `host_session_live`; called by P231 (reap_once).
"P290" host_session_live(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:76 `open_asks`; called by P239 (epic_gaps_live).
"P290" open_asks(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/settle.sh:147 `process_gone`; called by P231 (reap_once).
"P290" process_gone(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:169 `reap_confirm`; called by P231 (reap_once).
"P290" reap_confirm(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:192 `reap_move`; called by P239 (partial_validate_held).
"P290" reap_move(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/settle.sh:180 `reap_seen`; called by P231 (reap_once).
"P290" reap_seen(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:26 `reap_settle`; called by P231 (reap_once).
"P290" reap_settle(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _why: &str, _at: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:186 `reap_unstuck`; called by P239 (peer_ahead).
"P290" reap_unstuck(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:277 `restoring`; called by P231 (reap_once).
"P290" restoring(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:140 `run_label`; called by P231 (reap_once).
"P290" run_label(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/settle.sh:302 `settle_row`; called by P231 (reap_done_rows).
"P290" settle_row(_pass: &mut Pass, _arg1: &str, _it: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:635 `settle_sessionless`; called by P231 (reap_once).
"P290" settle_sessionless(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:221 `claude_pid_live`; taken over from P239's core.sh, which only P290 calls (claude_gone).
"P290" claude_pid_live(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:276 `harness_profiled`; taken over from P239's core.sh, which only P290 calls (run_label).
"P290" harness_profiled(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/adopt.sh:40 `headless_land`; taken over from P239's adopt.sh, which only P290 calls (merged_handoff).
"P290" headless_land(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:53 `item_end`; taken over from P239's core.sh, which only P290 calls (settle_item).
"P290" item_end(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:339 `note_add`; taken over from P239's core.sh, which only P290 calls (settle_item, settle_partial).
"P290" note_add(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:348 `note_head`; taken over from P239's core.sh, which only P290 calls (settle_partial).
"P290" note_head(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/adopt.sh:26 `own_parked_pr`; taken over from P239's adopt.sh, which only P290 calls (own_first_open).
"P290" own_parked_pr(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _arg6: &str, _arg7: &str, _arg8: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:233 `park_ledger`; taken over from P239's core.sh, which only P290 calls (claude_gone).
"P290" park_ledger(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> }

stub! {
/// lib/adopt.sh:169 `partial_validate_held`; taken over from P239's adopt.sh, which only P290 calls (settle_partial).
"P290" partial_validate_held(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:219 `partial_void`; taken over from P239's adopt.sh, which only P290 calls (settle_item).
"P290" partial_void(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:227 `peer_ahead`; taken over from P239's hosts.sh, which only P290 calls (reap_settle, settle_closed).
"P290" peer_ahead(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/adopt.sh:16 `pr_snap_line`; taken over from P239's adopt.sh, which only P290 calls (own_first_open, settle_item).
"P290" pr_snap_line(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }
