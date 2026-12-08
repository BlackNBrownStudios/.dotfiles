//! agent-queue's store core: the lock and its miss report, finding an item, its state, moving it.
//! The bash verbs reach it through `agent-queue store <op>` (cli) until they are ported.

pub mod cli;
pub mod lock;
pub mod miss;
pub mod store;
