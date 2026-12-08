//! agent-ask's native core, on agent-core's [`Ask`](agent_core::asks::Ask): the read verbs (`list`,
//! `count`, `show`, `decision`, `answer-names`, `resumable`), `mark-resumed` and `delivery-seen`, and
//! the `store` ops the bash libs call (the ask files, option naming, the locked field drop and
//! write, the answer and delivery state, reading a reply) until the verbs that call them are
//! ported (cli).

pub mod cli;
pub mod drop;
pub mod list;
pub mod reply;
pub mod set;
pub mod state;
