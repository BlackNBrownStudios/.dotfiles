//! agent-ask's native core, on agent-core's [`Ask`](agent_core::asks::Ask): the read verbs (`list`,
//! `count`, `show`, `decision`, `answer-names`, `resumable`) and the `store` ops the bash libs call
//! (the ask files, option naming, the locked field drop, reading a reply) until the verbs that call
//! them are ported (cli).

pub mod cli;
pub mod drop;
pub mod list;
pub mod reply;
