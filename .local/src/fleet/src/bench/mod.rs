//! fleet-bench's readers in Rust. The bash libs reach them through `fleet-bench store <op>` (cli)
//! until the verbs that call them are ported.

pub mod board;
pub mod cli;
pub mod findings;
pub mod items;
pub mod kpi;
pub mod landed;
pub mod outcomes;
pub mod prom;
pub mod review;
pub mod routes;
pub mod sample;
pub mod skills;
