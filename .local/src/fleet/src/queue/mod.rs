//! agent-queue's store core: the lock and its miss report, finding an item, its state, moving it.
//! The bash verbs reach it through `agent-queue store <op>` (cli) until they are ported. Beside
//! it, the pure decisions the gates and intake make: an ask's state (asks), the hold tags and their
//! board gates (tags, glob), whether a queued item may start (hold), who may add (admission), and who already holds a piece of work (owners).

pub mod admission;
pub mod asks;
pub mod cli;
pub mod glob;
pub mod hold;
pub mod lock;
pub mod miss;
pub mod owners;
pub mod store;
pub mod tags;
