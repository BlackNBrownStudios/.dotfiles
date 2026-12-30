//! The P237 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/queue.sh, lib/pace.sh and the kick group of lib/pass.sh.
//!
//! lib/pace.sh is ported (P237a, kickpace.rs), the round of picks (P237b, kickround.rs), its launch
//! (P237c, kicklaunch.rs) and the kick group of lib/pass.sh (P237d, kickwake.rs), each re-exported here; their
//! bash goes with P237e and P238b. core.sh's runnable pair and queue.sh's pass_order are here. The rest is signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

pub use super::kicklaunch::{
    item_pinned, slot_full, slot_full_mark, start_failed_end, start_items,
};
pub use super::kickpace::*;
pub use super::kickround::{
    held_settle, pick_item, pick_stop, place_store, probed_workers, round_picks, start_units,
    Place, Round, RoundPick,
};
pub use super::kickwake::{
    beside_mark, kick_serve, kick_serves, kick_yield_end, kick_yields, pass_wait, pass_waiting,
    pass_wake_room, Kick, Unfinished,
};
use super::locks::{pass_queue, Runnable};
use super::switch::{stub, Pass};
use crate::call::say;
use crate::json::Value;

/// lib/core.sh:421 `runnable_read`: the pass's split of the queue over its reads (locks.rs pass_queue), its
/// active snapshot when it holds one; a split that does not read says why on stderr.
fn runnable_read(pass: &Pass, sized: bool) -> Result<Runnable, String> {
    let snap = pass.pace.active_snap.as_deref();
    pass_queue(sized, snap, &pass.pace.scratch).inspect_err(|why| say(super::sys::TOOL, why))
}

/// lib/core.sh:414 `runnable` [--sizes], and `next_items`, its other name; called by P237 (kick_serve,
/// kick_start), P238 (pass_queue): the queued items the pass may start, `sized` joining each row's size.
pub fn runnable(pass: &mut Pass, sized: bool) -> Result<Vec<Value>, String> {
    Ok(runnable_read(pass, sized)?.kept)
}

/// lib/core.sh:419 `runnable_held`; called by P237 (held_mark): the queued items runnable leaves out, one JSON
/// object a line, each with its `held` gate.
pub fn runnable_held(pass: &mut Pass) -> Result<String, String> {
    let held = runnable_read(pass, false)?.held;
    Ok(held
        .iter()
        .map(Value::to_json)
        .collect::<Vec<_>>()
        .join("\n"))
}

/// lib/queue.sh:20 `pass_order` <items>; called by P237 (kick_serve), P238 (cmd_run): the items in the order a
/// pass starts them (runnow.rs), one JSON object a line; in queue order, said, when they do not read.
pub fn pass_order(pass: &Pass, items: &[Value]) -> String {
    let fresh_h = pass.pace.ask_fresh_h.trim().parse::<f64>().unwrap_or(0.0);
    match super::runnow::pass_order(items, crate::clock::now(), fresh_h) {
        Ok(lines) => lines.join("\n"),
        Err(_) => {
            say(
                super::sys::TOOL,
                "pass_order: the queue items could not be read, so they start in queue order",
            );
            items
                .iter()
                .map(Value::to_json)
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}

stub! {
/// lib/core.sh:300 `harness_sandbox`; taken over from P239's core.sh, which only P237 calls (prep_floor).
"P237" harness_sandbox(_pass: &mut Pass, _arg1: &str) -> Result<String, String> }

stub! {
/// lib/hosts.sh:167 `hosts_write`; taken over from P239's hosts.sh, which only P237 calls (cmd_kick).
"P237" hosts_write(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/core.sh:124 `item_skip`; taken over from P239's core.sh, which only P237 calls (claude_only_of, held_mark, lane_cached, pick_item, round_slot_hold, start_item_done, start).
"P237" item_skip(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:81 `remote_open`; taken over from P239's hosts.sh, which only P237 calls (load_why).
"P237" remote_open(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/hosts.sh:109 `route_place`; taken over from P239's hosts.sh, which only P237 calls (start_item_prep).
"P237" route_place(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/queue.sh:28 `run_queue` <item json lines> <room>; P237e ports it, kick_start calls it (P237d).
"P237" run_queue(_pass: &mut Pass, _items: &str, _room: i64) -> Result<i32, String> }

stub! {
/// lib/queue.sh:580 `start_item_prep` <item json> <i>; P237e ports it, round_picks calls it (P237b): it fills
/// `pass.round.picks[i]` (host, slug, harness, floor, verdict, acct, model, paced) and answers the bash's rc
/// (0 ready, 3 usage unreadable, 5 held).
"P237" start_item_prep(_pass: &mut Pass, _item: &str, _i: usize) -> Result<i32, String> }

stub! {
/// lib/trainee.sh:7 `trainee_load`; P238's (the ladder reads of trainee.sh), taken here as only pick_item calls it on this branch.
"P238" trainee_load(_pass: &mut Pass) -> Result<i32, String> }
