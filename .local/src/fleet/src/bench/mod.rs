//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod chain;
pub mod churn;
pub mod cli;
pub mod findings;
pub mod flow;
pub mod forecast;
pub mod kpi;
pub mod lead;
pub mod live;
pub mod notes;
pub mod orphans;
pub mod outcomes;
pub mod pipeline;
pub mod prom;
pub mod queue;
pub mod requests;
pub mod review;
pub mod routes;
pub mod sample;
pub mod scorecard;
pub mod startup;
pub mod wants;
