//! fleet-sessions' leaves: the bucket a row reads from its facts (bucket), the agent browsers a tick closes, the git facts a pass caches per
//! checkout (slug, forge remote, default base, fetch), a repo's PR-store list and
//! the PR-queue reads over the files it writes beside the PR cache (prs_store, prs), whose a PR is
//! and the validate verdict on its head (proof), and
//! the fact reads that call nothing back (the pending asks, heavy, restored and parked panes, the
//! stores' roots), the views over the state document (explain, close, the list, a worker's copy),
//! the wait reads over a session's processes (waits), the process probes that read them from /proc (probes) and its transcript's background tasks (tasks),
//! the wakes it scheduled (wakes), the queue items that carry it (handoffs), a row's own item, its
//! chain hold, dispatch tag, hand-over and plan (items), and the landing reads
//! of its open PR: the PR's owner and its wait (landing), and the run ledger reads: a branch's
//! runs and the CI an open PR's row reads (runs), the pass they read through (pass), the PR-store fills once a pass
//! (fills), the PRs a session or its items hold (own_prs) and whether its branch or PR was handed
//! on (handed), which open phases of its plan the queue's items hold (plan_items), a row's first
//! reads of its wait, item and asks (row), the pass's NIGHTLY rows (rows), the git facts a row reads (gitfacts), how its turn stopped and the
//! unlanded work it left in other repos it edited (stops), its CI health,
//! activity and plan words (health), and the tick's reads over a pass's rows: the board's cells and the `--json` rows (board), what moved, the rows
//! a blind source keeps, the eta cells, the overdue verdicts and the state document (tick), the
//! pass that builds every row from those reads and hands each to its tail (collect), and the driver
//! that runs a pass, ticks, and writes and publishes what it built (driver). The verbs (verbs) read
//! their settings once (conf), answer close --self from the pushed document (held) where a pass would be
//! blind or slow, and serve `store <op>` (cli): the pass's child and the single reads the tests call.
//! gone_coordinators is the coordinator-gone watch's probe.
//! empty_wakes is the Stop hook step (`sessions stop`) that stops a session re-arming an empty Monitor.

pub mod board;
pub mod browsers;
pub mod bucket;
pub mod cli;
pub mod close;
pub mod collect;
pub mod conf;
pub mod driver;
pub mod empty_wakes;
mod event_wait;
pub mod facts;
pub mod fills;
pub mod git;
pub mod gitfacts;
mod gone_coordinators;
pub mod handed;
pub mod handoffs;
pub mod health;
pub mod held;
pub mod items;
pub mod landing;
pub mod own_prs;
pub mod pass;
pub mod plan_items;
pub mod probes;
pub mod proof;
pub mod prs;
pub mod prs_store;
pub mod row;
pub mod rows;
pub mod runs;
pub mod stops;
pub mod tail;
pub mod tasks;
pub mod tick;
pub mod verbs;
pub mod views;
pub mod waits;
pub mod wakes;
pub mod worker_panel;
