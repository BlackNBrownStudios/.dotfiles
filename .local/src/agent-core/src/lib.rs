//! The agent session layer: every fact about a live agent session, read once and defined once,
//! with no UI. The agent panel (the Prefix+g chooser), hub-core (and through it the hub TUI) and
//! agent-web all read sessions through this crate, so no view re-implements session discovery,
//! transcript rules or the `list --json` contract and drifts.
//! It also holds [`fmt`], how a number reads on any of those surfaces, [`forge`], the one
//! Forgejo client (the fleet crate's `fleet-forge` is its CLI), [`merge_proof`], a repo's default
//! branch read offline, [`heap`], the malloc arena cap
//! the long-running views set before their first thread, and (feature `cli`) [`cli`], the
//! logger and SIGPIPE reset the one-shot CLIs share. Its verbs a bash tool calls (the live
//! sessions, a transcript, the state document's freshness) are the fleet crate's `agent-core` bin.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]

pub mod account;
pub mod admission;
pub mod agent;
pub mod asks;
pub mod audit;
pub mod board_feed;
pub mod caller;
pub mod capabilities;
#[cfg(feature = "cli")]
pub mod cli;
pub mod cmd;
pub mod conf;
pub mod dialog;
pub mod factory;
pub mod files;
pub mod fleet_state;
pub mod fmt;
pub mod forge;
pub mod heap;
pub mod launch_ready;
pub mod lines;
pub mod live;
pub mod machine_mode;
pub mod merge_proof;
pub mod names;
pub mod parked;
pub mod paths;
pub mod pick;
pub mod prefixes;
pub mod priority;
pub mod procmap;
pub mod prom;
pub mod send;
pub mod session;
pub mod settings;
pub mod sheet_rows;
pub mod shlib;
pub mod stages;
pub mod store;
pub mod tmux;
pub mod transcript;
pub mod verdicts;
pub mod vocab;
pub mod wake;

/// Whether `s` is a non-empty run of ASCII digits, as a bash `[[ $s =~ ^[0-9]+$ ]]` reads it.
pub fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A whole number written as digits alone, as `^[0-9]+$` reads one.
pub fn whole(s: &str) -> Option<u64> {
    digits(s).then(|| s.parse().ok()).flatten()
}

/// jq's truthiness: anything but null, false or missing.
pub(crate) fn truthy(v: Option<&serde_json::Value>) -> bool {
    !matches!(
        v,
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false))
    )
}

/// Epoch seconds now, 0 on a clock before 1970: the one clock read of the crate.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Epoch seconds now as the signed count (`now_secs` is the raw read, this its signed view) the fleet and hub code carry, 0 before 1970: the one
/// clock `fleet::clock::now` and `hub_core::jobs::now` re-export.
pub fn now() -> i64 {
    now_secs() as i64
}
