//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod churn;
pub mod cli;
pub mod events;
pub mod inflow;
pub mod kpi;
pub mod live;
pub mod outcomes;
pub mod startup;
