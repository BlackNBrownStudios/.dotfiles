//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod cli;
pub mod flow;
pub mod holds;
pub mod kpi;
pub mod ledger;
pub mod outcomes;
pub mod reds;
pub mod routes;
pub mod triage;
pub mod watch;

/// A reader's result: its value, or why jq would have failed.
pub(crate) type R<T> = Result<T, String>;
