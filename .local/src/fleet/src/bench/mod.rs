//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod cli;
pub mod flow;
pub mod kpi;
pub mod ledger;
pub mod outcomes;
pub mod reds;
