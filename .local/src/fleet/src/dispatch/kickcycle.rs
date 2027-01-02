//! The P237 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/queue.sh, lib/pace.sh and the kick group of lib/pass.sh.
//!
//! lib/pace.sh is ported (P237a, kickpace.rs), the round of picks (P237b, kickround.rs), its launch
//! (P237c, kicklaunch.rs), the kick group of lib/pass.sh (P237d, kickwake.rs) and the rest of lib/queue.sh with
//! the core.sh, hosts.sh and adopt.sh helpers only P237 calls (P237e: kickprep.rs, kickhosts.rs, kickunpark.rs),
//! each re-exported here; lib/queue.sh and lib/pace.sh are gone, and the kick group's bash goes with P238b.
//! core.sh's runnable pair, queue.sh's pass_order and trainee.sh's trainee_load are here. Each `pub fn` is the bash function of the same name, its arguments the bash's positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

pub use super::kickhosts::{hosts_write, remote_open};
pub use super::kicklaunch::{
    item_pinned, slot_full, slot_full_mark, start_failed_end, start_items,
};
pub use super::kickpace::*;
pub use super::kickprep::{
    harness_sandbox, item_skip, route_place, run_queue, start_item_prep, Routed,
};
pub use super::kickround::{
    held_settle, pick_item, pick_stop, place_store, probed_workers, round_picks, start_units,
    Place, Round, RoundPick,
};
pub use super::kickunpark::unpark_pr_waits;
pub use super::kickwake::{
    beside_mark, kick_serve, kick_serves, kick_yield_end, kick_yields, pass_wait, pass_waiting,
    pass_wake_room, Kick, Unfinished,
};
use super::locks::{pass_queue, Runnable};
use super::switch::Pass;
use fleet_base::call::say;
use fleet_base::json::Value;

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
    match super::runnow::pass_order(items, fleet_base::clock::now(), fresh_h) {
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

/// lib/trainee.sh:7 `trainee_load`; called by pick_item and P238 (probe_hosts, place_routed): the trainee block of
/// lanes.yaml (`model-lane trainee`) in TRAINEE_CONF, read once a process so the store ops that read it reuse it;
/// `{}` (no trainee lane) when it cannot be read.
pub fn trainee_load(_pass: &mut Pass) -> Result<i32, String> {
    if fleet_base::env_set("TRAINEE_CONF").is_some() {
        return Ok(0);
    }
    let r = super::sys::read(&["model-lane", "trainee"], None);
    let object =
        r.code == 0 && fleet_base::json::parse(&r.out).is_some_and(|v| matches!(v, Value::Obj(_)));
    fleet_base::exported::set("TRAINEE_CONF", if object { r.out.as_str() } else { "{}" });
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_the_order_cannot_read_start_in_queue_order_and_none_is_dropped() {
        let q =
            fleet_base::json::values(r#"{"slug":"b","tags":["red"]} {"slug":"a","tags":"red"}"#);
        let out = pass_order(&Pass::default(), &q);
        let slugs: Vec<String> = fleet_base::json::values(&out)
            .iter()
            .map(|v| v.at("slug").text())
            .collect();
        assert_eq!(slugs, ["b", "a"]);
        // NEGATIVE CONTROL: items that read are ordered, the red first
        let ok = fleet_base::json::values(r#"{"slug":"b"} {"slug":"a","tags":"red"}"#);
        let out = pass_order(&Pass::default(), &ok);
        assert_eq!(fleet_base::json::values(&out)[0].at("slug").text(), "a");
    }
}
