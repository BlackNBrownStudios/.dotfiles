//! The P231 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/reconcile.sh, lib/asks.sh, and the reap_once group of lib/settle.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};

stub! {
/// lib/asks.sh:6 `ask_read`; called by P239, P290 (ask_show, epic_gaps_live, open_asks).
"P231" ask_read(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/settle.sh:671 `cmd_reap`; called by P238, P239 (cmd_run, main, run_paused).
"P231" cmd_reap(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/reconcile.sh:568 `epic_verify_task`; called by P239 (reconcile_epics).
"P231" epic_verify_task(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:691 `file_holders`; called by P238 (lock_stale).
"P231" file_holders(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> }

stub! {
/// lib/asks.sh:18 `oom_ask`; called by P237 (pick_item).
"P231" oom_ask(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/reconcile.sh:592 `reap_archive`; called by P290 (reap_settle).
"P231" reap_archive(_pass: &mut Pass, _slug: &str, _arg2: &str, _sess: &str, _host: &str, _arg5: &str) -> Result<i32, String> }

stub! {
/// lib/settle.sh:713 `reap_reset`; called by P238 (route_settle).
"P231" reap_reset(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/reconcile.sh:219 `settle_answered_gates`; called by P239 (sheet_dead).
"P231" settle_answered_gates(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:271 `harness_launcher`; taken over from P239's core.sh, which only P231 calls (reap_once).
"P231" harness_launcher(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/hosts.sh:102 `host_takers`; taken over from P239's hosts.sh, which only P231 calls (oom_ask).
"P231" host_takers(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:211 `on_host`; taken over from P239's core.sh, which only P231 calls (reap_archive).
"P231" on_host(_pass: &mut Pass, _h: &str, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/hosts.sh:121 `oom_here`; taken over from P239's hosts.sh, which only P231 calls (oom_ask).
"P231" oom_here(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// epics.sh:20 `reconcile_epics`; taken over from P239's epics.sh, which only P231 calls (reap_reconcile).
"P231" reconcile_epics(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/sheet.sh:28 `sheet_dead`; taken over from P239's sheet.sh, which only P231 calls (settle_answered_gates, settle_cancelled_gate, settle_other_answer, settle_routed_gate).
"P231" sheet_dead(_pass: &mut Pass, _prof: &str, _p: &str, _id: &str, _g: &str, _why: &str, _board: &str) -> Result<i32, String> }

stub! {
/// lib/sheet.sh:12 `sheet_join`; taken over from P239's sheet.sh, which only P231 calls (ask_failed_rows, sheet_rejoin).
"P231" sheet_join(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str, _arg6: &str, _arg7: &str) -> Result<i32, String> }
