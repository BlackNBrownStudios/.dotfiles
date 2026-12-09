//! agent-ask's native core, on agent-core's [`Ask`](agent_core::asks::Ask): the read verbs (`list`,
//! `count`, `show`, `decision`, `answer-names`, `resumable`) and the `store` ops the bash libs call
//! (the ask files, option naming, the locked field drop and write, the answer and delivery state,
//! reading a reply) until the verbs that call them are ported (cli).

pub mod answer;
pub mod cli;
pub mod delay;
pub mod due;
pub mod drop;
pub mod judge;
pub mod learn;
pub mod list;
pub mod ops;
pub mod relay;
pub mod reply;
pub mod route;
pub mod set;
pub mod settle;
pub mod state;
pub mod sys;

use std::io;

/// The exit the bash verbs gave a call with no id, or a field refused.
pub(crate) const EX_BAD_CALL: i32 = 2; // mechanism: the bash verbs' usage exit
/// The exit the bash verbs gave for no such ask, or a write that failed.
pub(crate) const EX_MISSING: i32 = 1; // mechanism: the bash verbs' missing-ask exit

/// A store write's error as its exit: a refused field is a bad call, anything else a miss.
pub(crate) fn exit_of(e: &io::Error) -> i32 {
    if e.kind() == io::ErrorKind::InvalidInput {
        EX_BAD_CALL
    } else {
        EX_MISSING
    }
}
