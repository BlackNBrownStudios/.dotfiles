//! The P237 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/queue.sh, lib/pace.sh and the kick group of lib/pass.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::Pass;

/// lib/pace.sh:187 `acct_room`; called by P238, P239 (room_record, starved_run, unplaced).
pub fn acct_room(_p: &mut Pass) -> Result<String, String> {
    todo!("P237 acct_room")
}

/// lib/pass.sh:336 `beside_mark`; called by P238 (cmd_run).
pub fn beside_mark(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 beside_mark")
}

/// lib/pass.sh:341 `beside_reopen`; called by P239 (main).
pub fn beside_reopen(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 beside_reopen")
}

/// lib/pass.sh:366 `beside_shut`; called by P238 (cmd_run).
pub fn beside_shut(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 beside_shut")
}

/// lib/pass.sh:205 `cmd_kick`; called by P239 (main).
pub fn cmd_kick(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 cmd_kick")
}

/// lib/pass.sh:350 `early_promote`; called by P238 (cmd_run).
pub fn early_promote(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 early_promote")
}

/// lib/pace.sh:298 `gate`; called by P231, P238, P239 (ask_stuck, cmd_run, drop_cancelled_row, headless_land, own_parked_pr, reconcile_epics, rep).
pub fn gate(_p: &mut Pass) -> Result<String, String> {
    todo!("P237 gate")
}

/// lib/pace.sh:77 `held_mark`; called by P239 (main).
pub fn held_mark(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 held_mark")
}

/// lib/pace.sh:237 `held_on`; called by P239 (hand_host_why).
pub fn held_on(_p: &mut Pass, _arg1: &str, _arg2: &str, _rest: &[&str]) -> Result<String, String> {
    todo!("P237 held_on")
}

/// lib/pace.sh:111 `kick_cache`; called by P238 (room_record).
pub fn kick_cache(_p: &mut Pass, _arg1: &str) -> Result<String, String> {
    todo!("P237 kick_cache")
}

/// lib/pace.sh:29 `live_runs`; called by P238 (pass_room).
pub fn live_runs(_p: &mut Pass) -> Result<String, String> {
    todo!("P237 live_runs")
}

/// lib/pace.sh:65 `live_total`; called by P238 (cmd_run).
pub fn live_total(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 live_total")
}

/// lib/pace.sh:282 `load_gateway_down`; called by P239 (place_routed, probe_hosts, route_place).
pub fn load_gateway_down(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 load_gateway_down")
}

/// lib/pace.sh:50 `own_room`; called by P238 (pass_room).
pub fn own_room(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P237 own_room")
}

/// lib/pass.sh:278 `pass_wait`; called by P238 (cmd_run).
pub fn pass_wait(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P237 pass_wait")
}

/// lib/pass.sh:197 `serve_events`; called by P238 (cmd_run).
pub fn serve_events(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 serve_events")
}

/// lib/pace.sh:170 `shared_read`; called by P238 (ladder_counts).
pub fn shared_read(_p: &mut Pass, _arg1: &str, _rest: &[&str]) -> Result<i32, String> {
    todo!("P237 shared_read")
}

/// lib/queue.sh:520 `start_failed_end`; called by P239 (main).
pub fn start_failed_end(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P237 start_failed_end")
}

/// lib/queue.sh:74 `start_items`; called by P238 (cmd_run).
pub fn start_items(_p: &mut Pass, _items: &str, _room: &str) -> Result<i32, String> {
    todo!("P237 start_items")
}

/// lib/core.sh:300 `harness_sandbox`; taken over from P239's core.sh, which only P237 calls (prep_floor).
pub fn harness_sandbox(_p: &mut Pass, _arg1: &str) -> Result<String, String> {
    todo!("P237 harness_sandbox")
}

/// lib/hosts.sh:167 `hosts_write`; taken over from P239's hosts.sh, which only P237 calls (cmd_kick).
pub fn hosts_write(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P237 hosts_write")
}

/// lib/core.sh:437 `item_headline`; taken over from P239's core.sh, which only P237 calls (held_mark).
pub fn item_headline(_p: &mut Pass, _arg1: &str) -> Result<String, String> {
    todo!("P237 item_headline")
}

/// lib/core.sh:448 `item_pinned`; taken over from P239's core.sh, which only P237 calls (prep_floor, start_item_done, start_item_prep).
pub fn item_pinned(_p: &mut Pass, _arg1: &str) -> Result<i32, String> {
    todo!("P237 item_pinned")
}

/// lib/core.sh:124 `item_skip`; taken over from P239's core.sh, which only P237 calls (claude_only_of, held_mark, lane_cached, pick_item, round_slot_hold, start_item_done, start).
pub fn item_skip(
    _p: &mut Pass,
    _arg1: &str,
    _arg2: &str,
    _arg3: &str,
    _arg4: &str,
) -> Result<i32, String> {
    todo!("P237 item_skip")
}

/// lib/core.sh:367 `next_items`; taken over from P239's core.sh, which only P237 calls (kick_serve, kick_start).
pub fn next_items(_p: &mut Pass, _rest: &[&str]) -> Result<String, String> {
    todo!("P237 next_items")
}

/// lib/hosts.sh:19 `place_store`; taken over from P239's hosts.sh, which only P237 calls (holder_room, live_store_flags, pick_item, workflow_scope_why).
pub fn place_store(_p: &mut Pass, _rest: &[&str]) -> Result<String, String> {
    todo!("P237 place_store")
}

/// lib/hosts.sh:81 `remote_open`; taken over from P239's hosts.sh, which only P237 calls (load_why).
pub fn remote_open(_p: &mut Pass) -> Result<i32, String> {
    todo!("P237 remote_open")
}

/// lib/hosts.sh:109 `route_place`; taken over from P239's hosts.sh, which only P237 calls (start_item_prep).
pub fn route_place(_p: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> {
    todo!("P237 route_place")
}

/// lib/core.sh:465 `runnable_held`; taken over from P239's core.sh, which only P237 calls (held_mark).
pub fn runnable_held(_p: &mut Pass) -> Result<String, String> {
    todo!("P237 runnable_held")
}

/// lib/hosts.sh:94 `slot_full`; taken over from P239's hosts.sh, which only P237 calls (round_slot_hold, start_round_run).
pub fn slot_full(_p: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> {
    todo!("P237 slot_full")
}

/// lib/hosts.sh:93 `slot_full_mark`; taken over from P239's hosts.sh, which only P237 calls (start_item_done).
pub fn slot_full_mark(_p: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> {
    todo!("P237 slot_full_mark")
}
