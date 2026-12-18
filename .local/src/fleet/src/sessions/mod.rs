//! fleet-sessions' leaves: the bucket a row reads from its facts (bucket), the agent browsers a tick closes, the git facts a pass caches per
//! checkout (slug, forge remote, default base, fetch), a repo's PR-store list and
//! the PR-queue reads over the files it writes beside the PR cache (prs_store, prs), whose a PR is
//! and the validate verdict on its head (proof), the shepherd ledger and session labels (mark, escalate, label), and
//! the fact reads that call nothing back (the pending asks, heavy, restored and parked panes, the
//! stores' roots), and the views over the state document (explain, close, the list, a worker's copy).
//! The bash reaches them through `fleet-sessions store <op>` (cli), one-line wrappers in its libs,
//! until the passes that call them are ported.

pub mod browsers;
pub mod bucket;
pub mod cli;
pub mod facts;
pub mod git;
pub mod ledger;
pub mod proof;
pub mod prs;
pub mod prs_store;
pub mod views;
