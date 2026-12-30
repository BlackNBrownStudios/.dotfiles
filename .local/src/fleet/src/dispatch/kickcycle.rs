//! The P237 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/queue.sh, lib/pace.sh and the kick group of lib/pass.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};

stub! {
/// lib/pace.sh:187 `acct_room`; called by P238, P239 (room_record, starved_run, unplaced).
"P237" acct_room(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/pass.sh:336 `beside_mark`; called by P238 (cmd_run).
"P237" beside_mark(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:341 `beside_reopen`; called by P239 (main).
"P237" beside_reopen(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:366 `beside_shut`; called by P238 (cmd_run).
"P237" beside_shut(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:205 `cmd_kick`; called by P239 (main).
"P237" cmd_kick(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:350 `early_promote`; called by P238 (cmd_run).
"P237" early_promote(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pace.sh:298 `gate`; called by P231, P238, P239 (ask_stuck, cmd_run, drop_cancelled_row, headless_land, own_parked_pr, reconcile_epics, rep).
"P237" gate(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/pace.sh:77 `held_mark`; called by P239 (main).
"P237" held_mark(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pace.sh:237 `held_on`; called by P239 (hand_host_why).
"P237" held_on(_pass: &mut Pass, _arg1: &str, _arg2: &str, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/pace.sh:111 `kick_cache`; called by P238 (room_record).
"P237" kick_cache(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/pace.sh:29 `live_runs`; called by P238 (pass_room).
"P237" live_runs(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/pace.sh:65 `live_total`; called by P238 (cmd_run).
"P237" live_total(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pace.sh:282 `load_gateway_down`; called by P239 (place_routed, probe_hosts, route_place).
"P237" load_gateway_down(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pace.sh:50 `own_room`; called by P238 (pass_room).
"P237" own_room(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:278 `pass_wait`; called by P238 (cmd_run).
"P237" pass_wait(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:197 `serve_events`; called by P238 (cmd_run).
"P237" serve_events(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pace.sh:170 `shared_read`; called by P238 (ladder_counts).
"P237" shared_read(_pass: &mut Pass, _arg1: &str, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/queue.sh:520 `start_failed_end`; called by P239 (main).
"P237" start_failed_end(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/queue.sh:74 `start_items`; called by P238 (cmd_run).
"P237" start_items(_pass: &mut Pass, _items: &str, _room: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:300 `harness_sandbox`; taken over from P239's core.sh, which only P237 calls (prep_floor).
"P237" harness_sandbox(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/hosts.sh:167 `hosts_write`; taken over from P239's hosts.sh, which only P237 calls (cmd_kick).
"P237" hosts_write(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:437 `item_headline`; taken over from P239's core.sh, which only P237 calls (held_mark).
"P237" item_headline(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/core.sh:448 `item_pinned`; taken over from P239's core.sh, which only P237 calls (prep_floor, start_item_done, start_item_prep).
"P237" item_pinned(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:124 `item_skip`; taken over from P239's core.sh, which only P237 calls (claude_only_of, held_mark, lane_cached, pick_item, round_slot_hold, start_item_done, start).
"P237" item_skip(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:367 `next_items`; taken over from P239's core.sh, which only P237 calls (kick_serve, kick_start).
"P237" next_items(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/hosts.sh:19 `place_store`; taken over from P239's hosts.sh, which only P237 calls (holder_room, live_store_flags, pick_item, workflow_scope_why).
"P237" place_store(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

stub! {
/// lib/hosts.sh:81 `remote_open`; taken over from P239's hosts.sh, which only P237 calls (load_why).
"P237" remote_open(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:109 `route_place`; taken over from P239's hosts.sh, which only P237 calls (start_item_prep).
"P237" route_place(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:465 `runnable_held`; taken over from P239's core.sh, which only P237 calls (held_mark).
"P237" runnable_held(_pass: &mut Pass) -> Result<String, String> }

stub! {
/// lib/hosts.sh:94 `slot_full`; taken over from P239's hosts.sh, which only P237 calls (round_slot_hold, start_round_run).
"P237" slot_full(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:93 `slot_full_mark`; taken over from P239's hosts.sh, which only P237 calls (start_item_done).
"P237" slot_full_mark(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }
