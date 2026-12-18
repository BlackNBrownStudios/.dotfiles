//! fleet-sessions' leaves: the bucket a row reads from its facts (bucket), the agent browsers a tick closes, the git facts a pass caches per
//! checkout (slug, forge remote, default base, fetch), the PR-queue reads over the files a pass
//! writes beside its PR cache, the shepherd ledger and session labels (mark, escalate, label), and
//! the fact reads that call nothing back (the pending asks, heavy, restored and parked panes, the
//! stores' roots), the views over the state document (explain, close, the list, a worker's copy),
//! the wait reads over a session's processes (waits) and its transcript's background tasks (tasks),
//! the wakes it scheduled (wakes) and the queue items that carry it (handoffs).
//! The bash reaches them through `fleet-sessions store <op>` (cli), one-line wrappers in its libs,
//! until the passes that call them are ported.

pub mod browsers;
pub mod bucket;
pub mod cli;
pub mod facts;
pub mod git;
pub mod handoffs;
pub mod ledger;
pub mod prs;
pub mod tasks;
pub mod views;
pub mod waits;
pub mod wakes;
