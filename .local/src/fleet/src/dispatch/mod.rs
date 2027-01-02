//! fleet-dispatch's Rust side. The bash entry stays the tool until its phases land (P124 to P143 of
//! the port plan); each phase ports the functions of one call-depth band into this module and the
//! bash reaches them through `fleet-dispatch store <op>` (cli); a verb whose bash is gone runs
//! native, listed in verbs. Two PR verbs: adopt-prs, the owner item of a stranded or blocked PR
//! (adopt), and validate, a second agent's review of a PR head (validate), with the workflow-scope
//! tag a requeue stamps (scope); the ladder's verbs (ladder, runend, rollup_pass, direct).
//! Reap's row closers are closers, its orphan sweep orphans, its asks' holds askhome and the items it cannot settle stuck; the gates that
//! follow a dropped row's work are movedgates, and the Inbox lines to shape inboxplan.
//! Where an item runs: which repos the forge bot may push to (grants), the memory and thread room of a
//! machine (mem), the table of them the pass probed (place) with the rows made from it (hostrows),
//! and the machine a start is placed on (route); which harness may take it is routing.
//! Whether a run on a worker still lives is hostlive, the workers' readiness probe probe.
//! What the verbs reach outside the crate is sys.

pub mod active;
pub mod adopt;
pub mod ahead;
pub mod approved;
pub mod askhome;
mod askverdict;
pub mod board;
pub mod brief;
pub mod candidates;
pub mod cli;
pub mod closers;
pub mod covered;
pub mod direct;
pub mod epicask;
pub mod events;
pub mod feed;
pub mod fill;
pub(crate) mod grants;
pub(crate) mod greenreap;
pub mod headroom;
pub mod held;
pub mod heldrows;
pub mod holding;
pub mod hop;
pub mod hostlive;
mod hostrows;
pub mod hosts;
pub mod inboxplan;
pub mod jobs;
mod judging;
pub mod kick;
pub mod ladder;
pub mod landed;
pub mod lanepick;
mod lateconflict;
pub mod launch;
pub mod ledgers;
pub mod live;
pub mod locks;
pub mod lost;
mod lostclose;
mod merged_wake;
pub mod movedgates;
pub(crate) mod op;
pub mod orphans;
pub mod pace;
pub mod partial;
mod pass_lines;
pub mod pass_log;
mod pick;
pub mod picks;
pub(crate) mod place;
pub mod probe;
pub mod profiles;
pub mod promote;
mod promote_tags;
mod provscan;
pub mod queued;
pub mod rank;
pub mod reads;
pub mod ready;
mod reapclose;
pub mod record;
pub mod records;
mod redhold;
pub mod restore;
pub mod resume;
pub mod rollup;
pub mod rollup_pass;
pub mod roundnext;
mod roundtail;
mod route;
mod routerows;
pub mod rowfacts;
pub mod rowstate;
mod rowstate_contract;
mod rowstate_facts;
mod rowstate_group;
pub mod runend;
pub mod runnow;
pub mod scope;
mod sheet;
mod sheettidy;
pub mod skips;
pub mod stack;
pub mod stage;
pub mod stage_finish;
mod stage_limit;
pub mod stage_route;
mod stage_worker;
pub mod stalled;
pub mod start;
mod startargs;
mod startfresh;
pub mod startload;
pub mod startrows;
pub mod startrun;
pub mod starve;
pub mod starved;
pub mod stats;
pub mod status;
mod stranded;
pub mod stuck;
pub mod suggest;
pub mod sys;
mod take_epic;
mod takeover;
pub mod trainee;
pub mod trainee_gate;
pub mod trainee_verbs;
pub mod verbs;
pub mod verdicts;
pub mod walk;
pub mod walkload;
pub mod worker;

// What the pass reads before a start: the gates, the leases, the load, the marks and the board snapshots.
mod blocker;
pub mod claude_start;
pub mod gate;
pub mod gateway;
pub mod headless;
pub mod lease;
pub mod load;
pub mod marks;
pub(crate) mod mem;
pub mod mergeask;
pub mod parked;
pub mod prreds;
mod prtree;
pub mod routing;
pub mod snap;
pub mod source_gate;

// The switch-over (P295, branch `port/dispatch-switch`): the parts of the last bash port and the base they share.
mod boardreads;
pub mod entry;
pub mod kickcycle;
pub mod kickearly;
pub mod kickhosts;
pub mod kicklaunch;
pub mod kickpace;
pub mod kickprep;
pub mod kickround;
pub mod kickunpark;
pub mod kickwake;
pub mod pass;
mod passentry;
mod passreads;
pub mod reap;
mod reapepics;
pub mod reaploop;
mod reapplans;
mod reconcile;
pub mod restorepull;
pub mod settle;
#[cfg(test)]
mod settle_flow_tests;
mod settle_state;
pub mod settle_tree;
pub mod superseded;
pub mod switch;

use fleet_base::json::Value;

/// A value as `$(jq -r ...)` hands it to bash: a string raw, anything else as compact JSON, with
/// the trailing newlines command substitution strips.
pub(crate) fn shell_text(v: &Value) -> String {
    v.text().trim_end_matches('\n').to_string()
}

/// `$(jq -r '.key // empty')`: the key's text when jq reads it as true, else nothing.
pub(crate) fn key_text(it: &Value, key: &str) -> String {
    let v = it.at(key);
    if v.truthy() {
        shell_text(v)
    } else {
        String::new()
    }
}
