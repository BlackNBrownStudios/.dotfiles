//! The P231 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/reconcile.sh, lib/asks.sh, and the reap_once group of lib/settle.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::Pass;

/// lib/asks.sh:6 `ask_read`; called by P239, P290 (ask_show, epic_gaps_live, open_asks).
pub fn ask_read(_p: &mut Pass, _rest: &[&str]) -> Result<String, String> {
    todo!("P231 ask_read")
}

/// lib/settle.sh:671 `cmd_reap`; called by P238, P239 (cmd_run, main, run_paused).
pub fn cmd_reap(_p: &mut Pass) -> Result<i32, String> {
    todo!("P231 cmd_reap")
}

/// lib/reconcile.sh:568 `epic_verify_task`; called by P239 (reconcile_epics).
pub fn epic_verify_task(
    _p: &mut Pass,
    _arg1: &str,
    _arg2: &str,
    _arg3: &str,
    _arg4: &str,
    _arg5: &str,
) -> Result<i32, String> {
    todo!("P231 epic_verify_task")
}

/// lib/settle.sh:691 `file_holders`; called by P238 (lock_stale).
pub fn file_holders(_p: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> {
    todo!("P231 file_holders")
}

/// lib/asks.sh:18 `oom_ask`; called by P237 (pick_item).
pub fn oom_ask(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P231 oom_ask")
}

/// lib/reconcile.sh:592 `reap_archive`; called by P290 (reap_settle).
pub fn reap_archive(
    _p: &mut Pass,
    _slug: &str,
    _arg2: &str,
    _sess: &str,
    _host: &str,
    _arg5: &str,
) -> Result<i32, String> {
    todo!("P231 reap_archive")
}

/// lib/settle.sh:713 `reap_reset`; called by P238 (route_settle).
pub fn reap_reset(_p: &mut Pass) -> Result<String, String> {
    todo!("P231 reap_reset")
}

/// lib/reconcile.sh:219 `settle_answered_gates`; called by P239 (sheet_dead).
pub fn settle_answered_gates(_p: &mut Pass) -> Result<i32, String> {
    todo!("P231 settle_answered_gates")
}

/// lib/core.sh:271 `harness_launcher`; taken over from P239's core.sh, which only P231 calls (reap_once).
pub fn harness_launcher(_p: &mut Pass, _arg1: &str) -> Result<String, String> {
    todo!("P231 harness_launcher")
}

/// lib/hosts.sh:102 `host_takers`; taken over from P239's hosts.sh, which only P231 calls (oom_ask).
pub fn host_takers(_p: &mut Pass, _arg1: &str, _arg2: &str) -> Result<String, String> {
    todo!("P231 host_takers")
}

/// lib/core.sh:211 `on_host`; taken over from P239's core.sh, which only P231 calls (reap_archive).
pub fn on_host(_p: &mut Pass, _h: &str, _rest: &[&str]) -> Result<String, String> {
    todo!("P231 on_host")
}

/// lib/hosts.sh:121 `oom_here`; taken over from P239's hosts.sh, which only P231 calls (oom_ask).
pub fn oom_here(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P231 oom_here")
}

/// epics.sh:20 `reconcile_epics`; taken over from P239's epics.sh, which only P231 calls (reap_reconcile).
pub fn reconcile_epics(_p: &mut Pass) -> Result<i32, String> {
    todo!("P231 reconcile_epics")
}

/// lib/sheet.sh:28 `sheet_dead`; taken over from P239's sheet.sh, which only P231 calls (settle_answered_gates, settle_cancelled_gate, settle_other_answer, settle_routed_gate).
pub fn sheet_dead(
    _p: &mut Pass,
    _prof: &str,
    _p: &str,
    _id: &str,
    _g: &str,
    _why: &str,
    _board: &str,
) -> Result<i32, String> {
    todo!("P231 sheet_dead")
}

/// lib/sheet.sh:12 `sheet_join`; taken over from P239's sheet.sh, which only P231 calls (ask_failed_rows, sheet_rejoin).
pub fn sheet_join(
    _p: &mut Pass,
    _arg1: &str,
    _arg2: &str,
    _arg3: &str,
    _arg4: &str,
    _arg5: &str,
    _arg6: &str,
    _arg7: &str,
) -> Result<i32, String> {
    todo!("P231 sheet_join")
}
