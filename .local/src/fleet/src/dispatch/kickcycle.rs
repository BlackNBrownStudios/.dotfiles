//! The P237 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/queue.sh, lib/pace.sh and the kick group of lib/pass.sh.
//!
//! lib/pace.sh is ported (P237a, kickpace.rs), the round of picks (P237b, kickround.rs) and its launch
//! (P237c, kicklaunch.rs), each re-exported here; their bash goes with P237e. The rest is signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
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
use super::switch::{stub, Pass};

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
/// lib/pass.sh:278 `pass_wait`; called by P238 (cmd_run).
"P237" pass_wait(_pass: &mut Pass, _arg1: &str) -> Result<i32, String> }

stub! {
/// lib/pass.sh:197 `serve_events`; called by P238 (cmd_run).
"P237" serve_events(_pass: &mut Pass) -> Result<i32, String> }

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
/// lib/core.sh:367 `next_items`; taken over from P239's core.sh, which only P237 calls (kick_serve, kick_start).
"P237" next_items(_pass: &mut Pass, _rest: &[&str]) -> Result<String, String> }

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
/// lib/pass.sh:312 `kick_yields`; rc 0 when a kick stops for a waiting pass; P237d ports it, round_picks calls it (P237b).
"P237" kick_yields(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/queue.sh:580 `start_item_prep` <item json> <i>; P237e ports it, round_picks calls it (P237b): it fills
/// `pass.round.picks[i]` (host, slug, harness, floor, verdict, acct, model, paced) and answers the bash's rc
/// (0 ready, 3 usage unreadable, 5 held).
"P237" start_item_prep(_pass: &mut Pass, _item: &str, _i: usize) -> Result<i32, String> }

stub! {
/// lib/trainee.sh:7 `trainee_load`; P238's (the ladder reads of trainee.sh), taken here as only pick_item calls it on this branch.
"P238" trainee_load(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:446 `kick_serves`; rc 0 when this round's launches are a kick's to serve a wake beside (P237d),
/// round_wait calls it (P237c).
"P237" kick_serves(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:467 `kick_serve`; one round of starts beside a round's launches (P237d), round_wait calls it
/// (P237c): rc 1 when the round serves no more, 2 when the serve's launches failed a run. It adds its starts to
/// `Round::serve_started` (start_round_one does) and sets `Round::kick_serving` while it runs.
"P237" kick_serve(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:318 `kick_yield_end`; the end of a kick that stopped for a waiting pass (P237d), start_items
/// calls it (P237c).
"P237" kick_yield_end(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/pass.sh:393 `pass_wake_room` <started>; a pass's start loop reads its room again after a wake (P237d),
/// start_items calls it (P237c): sets `Round::room` to <started> plus what fits now, rc 0 when that is more.
"P237" pass_wake_room(_pass: &mut Pass, _started: i64) -> Result<i32, String> }
