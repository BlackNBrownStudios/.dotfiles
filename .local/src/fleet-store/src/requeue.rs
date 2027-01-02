//! The one requeue rule: the headers an item loses when it goes back to queued, read by agent-queue's
//! move, reopen and restore and by store-sync's twin settle.

/// The headers a move back to queued drops. Back in the queue, the item runs nowhere: the next start
/// launches a fresh session and records it, and until then a stale `session:` points shepherd and
/// fleet-sessions at a window that no longer works it. `sessions:` stays: it is the history of who worked
/// the item. lane_run goes too, as the next start logs a run of its own, and host:, since the next start may
/// run it here (queued_stamps keeps it as `ran_on:`, and origin as `last_origin:`), and pos, a place in the queue (ar-8246). store-sync keeps a requeue over the run it ended with
/// the same drops (store_sync::twins); both read it here, so agent-core links no queue code.
pub const REQUEUE_DROPS: [&str; 9] = [
    "session",
    "window",
    "started",
    "review",
    "origin",
    "lane_run",
    "host",
    "desk_start",
    "pos",
];
