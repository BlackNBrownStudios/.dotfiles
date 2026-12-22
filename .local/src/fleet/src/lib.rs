//! The fleet tools in Rust. Each tool keeps its old name as a `[[bin]]` and is ported verb by verb
//! (the strangler plan, `~/.agent/plans/_live/plesa-wlak-me-through-expressive-hamster.md`): its
//! front runs a ported verb natively and execs the bash entry for every other.
// Only `mod` lines live here: tests/pick.sh takes a change to such a file as running no code of its own.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]

pub mod acct;
pub mod ask;
pub mod bench;
pub mod board_keys;
pub mod budget;
pub mod call;
pub mod calls;
pub mod claude_end;
pub mod clock;
pub mod core_cli;
pub mod day_log;
pub mod dispatch;
pub mod dispatch_conf;
pub mod ere;
pub mod forge;
pub mod front;
pub mod hash;
pub mod hosts;
pub mod json;
pub mod jsonl;
pub mod judge;
pub mod kept;
pub mod kinds;
pub mod land;
pub mod lane_runs;
pub mod links_rules;
pub mod live_sessions;
pub mod moved;
pub mod outcome_rows;
pub mod outcomes;
pub mod planlinks;
pub mod plans;
pub mod proc;
pub mod promtext;
pub mod proof;
pub mod queue;
pub mod row_tags;
pub mod runtypes;
pub mod schedules;
pub mod session_outcomes;
pub mod sessions;
pub mod sha1;
pub mod sha256;
pub mod shepherd;
pub mod signals;
pub mod stopped_line;
pub mod store;
pub mod streaks;
pub mod switches;
pub mod test_pick;
#[cfg(test)]
pub(crate) mod test_util;
pub mod triage_files;
pub mod usage;
