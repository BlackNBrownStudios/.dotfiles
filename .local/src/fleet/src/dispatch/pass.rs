//! The P238 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/pass.sh (cmd_run and the pass steps) and the ladder reads of lib/trainee.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};

stub! {
/// lib/pass.sh:559 `cmd_run`; called by P239 (main).
"P238" cmd_run(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/trainee.sh:478 `direct_why`; called by P237 (prep_floor).
"P238" direct_why(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:115 `pass_mark`; called by P231, P237, P239 (cmd_kick, cmd_reap, kick_serve, kick_start, main, reap_once, reap_reconcile, reap_steps).
"P238" pass_mark(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:160 `pass_reset`; called by P237 (kick_start).
"P238" pass_reset(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:171 `pass_room`; called by P237 (kick_serve, kick_start, pass_wake_room).
"P238" pass_room(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:140 `pass_steps_end`; called by P239 (main).
"P238" pass_steps_end(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:84 `room_flush`; called by P237, P239 (main, round_picks).
"P238" room_flush(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:125 `room_reads_said`; called by P237 (kick_serve, kick_start).
"P238" room_reads_said(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/pass.sh:124 `room_said`; called by P237 (kick_serve, kick_start).
"P238" room_said(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/pass.sh:668 `route_settle`; called by P239 (main).
"P238" route_settle(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:505 `run_args`; called by P239 (main).
"P238" run_args(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/pass.sh:8 `settle`; called by P231, P237, P239, P290 (cmd_kick, held_settle, kick_start, kick_yields, lane_cached, live_store_flags, load_read, ).
"P238" settle(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:257 `candidates_write`; taken over from P239's hosts.sh, which only P238 calls (cmd_run).
"P238" candidates_write(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:140 `head_skip`; taken over from P239's core.sh, which only P238 calls (cmd_run).
"P238" head_skip(_pass: &mut Pass, _arg1: &str, _q: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:182 `hosts_probe_write`; taken over from P239's hosts.sh, which only P238 calls (cmd_run).
"P238" hosts_probe_write(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/core.sh:371 `pass_queue`; taken over from P239's core.sh, which only P238 calls (cmd_run).
"P238" pass_queue(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:33 `place_routed`; taken over from P239's hosts.sh, which only P238 calls (room_record).
"P238" place_routed(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/hosts.sh:48 `probe_hosts`; taken over from P239's hosts.sh, which only P238 calls (pass_room).
"P238" probe_hosts(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:112 `routed_record`; taken over from P239's row-facts.sh, which only P238 calls (provider_hold_scan).
"P238" routed_record(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/row-facts.sh:109 `row_state_write`; taken over from P239's row-facts.sh, which only P238 calls (provider_hold_scan).
"P238" row_state_write(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:74 `workers_free`; taken over from P239's hosts.sh, which only P238 calls (pass_room).
"P238" workers_free(_pass: &mut Pass) -> Result<String, String> }
