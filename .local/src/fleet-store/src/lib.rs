//! The fleet's records and the readers every tool above them shares: the agent queue and its ask
//! store (`queue`, `store`), plans and their rules and links, board keys and row tags, lane runs,
//! the hosts roster and this machine, proof, and the dispatch settings and stage holds an
//! `agent-queue add` reads. Layer 1 (`.config/shape-grow/coupling.conf`): it names no actor, so the
//! tools that act on the queue (fleet's ask, dispatch, land, shepherd) sit above it.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]
#![cfg_attr(
    test,
    allow(
        dead_code_pub_in_binary,
        reason = "a library's test build is an executable, where a pub item no test calls would be reported"
    )
)]

pub mod board_keys;
pub mod dispatch_conf;
pub mod hosts;
pub mod lane_runs;
pub mod links_rules;
pub mod machine;
pub mod planlinks;
pub mod planphase;
pub mod planrules;
pub mod plans;
pub mod proof;
pub mod queue;
pub mod requeue;
pub mod row_tags;
pub mod stage_hold;
pub mod store;
pub mod wake_signal;

/// The project map's path, its variables read through [`fleet_base::var`], so a test's scripted variables reach it.
pub fn map_path() -> std::path::PathBuf {
    project_map::map_path_by(fleet_base::var)
}
