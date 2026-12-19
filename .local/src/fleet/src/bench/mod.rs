//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod canary;
pub mod chain;
pub mod chain_local;
pub mod churn;
pub mod cli;
pub mod epic_idle;
pub mod epics_view;
pub mod events;
pub mod findings;
pub mod finished;
pub mod flow;
pub mod forecast;
pub mod holds;
pub mod inflow;
pub mod items;
pub mod kpi;
pub mod kpi_logs;
pub mod landed;
pub mod lead;
pub mod ledger;
pub mod live;
pub mod models;
pub mod notes;
pub mod orphans;
pub mod outcomes;
pub mod pipeline;
pub mod prom;
pub mod prs;
pub mod queue;
pub mod ready;
pub mod records;
pub mod reds;
pub mod reds_ops;
pub mod requests;
pub mod review;
pub mod routes;
pub mod rules;
pub mod rules_ops;
pub mod sample;
pub mod scorecard;
pub mod sizes;
pub mod skills;
pub mod sources;
pub mod startup;
pub mod throughput;
pub mod triage;
pub mod unrecorded;
pub mod vals;
pub mod waits;
pub mod wants;
pub mod watch;
pub mod worktrees;

/// A reader's result: its value, or why jq would have failed.
pub(crate) type R<T> = Result<T, String>;
