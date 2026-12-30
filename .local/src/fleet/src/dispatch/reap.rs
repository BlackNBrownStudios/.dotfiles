//! The P231 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/reconcile.sh, lib/asks.sh, and the reap_once group of lib/settle.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};
use super::sys;

/// lib/asks.sh `ask_read`: agent-ask's answer to these words, its stdout trimmed, its stderr dropped; fails on a
/// nonzero exit. `$AGENT_ASK` when set (a test's stub, as ask/forqueue.rs posts), else agent-ask in this process.
pub fn ask_read(_pass: &mut Pass, rest: &[&str]) -> Result<String, String> {
    let (rc, out) = match crate::var("AGENT_ASK") {
        a if !a.is_empty() => {
            let r = sys::read(&[[a.as_str()].as_slice(), rest].concat(), Some(""));
            (r.code, r.out)
        }
        _ => {
            let r = crate::ask::TOOL.call(rest).run();
            (r.rc, r.out.trim_end_matches('\n').to_string())
        }
    };
    match rc {
        0 => Ok(out),
        _ => Err(format!(
            "agent-ask {} exited {rc}",
            rest.first().unwrap_or(&"")
        )),
    }
}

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
