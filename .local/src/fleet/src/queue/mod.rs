//! agent-queue's store core: the lock and its miss report, finding an item, its state, moving it.
//! The bash verbs reach it through `agent-queue store <op>` (cli) until they are ported. Beside
//! it, the pure decisions the gates and intake make: asks, hold tags (tags, glob), whether an item may
//! start (hold), the gate verb and its writers (board, gate, writers, gateops), admission and owners.

pub mod admission;
pub mod asks;
pub mod board;
pub mod cli;
pub mod gate;
pub mod gateops;
pub mod glob;
pub mod hold;
pub mod lock;
pub mod miss;
pub mod owners;
pub mod store;
pub mod tags;
pub mod writers;
