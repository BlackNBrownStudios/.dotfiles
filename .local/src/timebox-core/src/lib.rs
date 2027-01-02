//! `timebox-core` — the pure logic of the timebox tool, shared by the CLI today
//! and the Phase-2 HTTP API / Phase-3 web backend tomorrow.
//!
//! Design invariant: **elapsed time is computed, never ticked**. A stopwatch stores
//! an anchor (`started_at`) plus banked seconds (`accumulated_s`); its elapsed time is
//! `accumulated_s + (now - started_at)` while running. Recurring laps are likewise a
//! pure function of elapsed time, so pausing a stopwatch pauses its lap cadence for
//! free and nothing needs to run in the background to keep time.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]
#![cfg_attr(
    test,
    allow(
        dead_code_pub_in_binary,
        reason = "a library's test build is an executable, where a pub item no test calls would be reported"
    )
)]

pub mod dur;
pub mod event;
mod stamp;
pub mod state;
pub mod stats;
pub mod store;

pub use event::{Event, EventKind};
pub use state::{Alerts, Queue, RunState, Snapshot, Stopwatch, Task};
