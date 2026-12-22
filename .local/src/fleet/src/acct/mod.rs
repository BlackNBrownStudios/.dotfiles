//! claude-acct, all in Rust. The core (which account a process runs under, the claudes that are
//! live, an account's email) and the gateway and route probes (route); the launch verbs (pick, run,
//! scope, link, plans-store, the token verbs, setup-token, check tokens) and the park verbs (park,
//! unpark, move, cancel-ci, trust) (launch); the report verbs (status, room, check, textfile,
//! gateway, models, usage-source, source-host, cost, accounts-json) with their I/O (cli) over the
//! pure report computations (report); the source readers (Claude's rate-limit headers, a LiteLLM
//! budget, Codex's rollouts; read) and the usage pass over them, its caches and the live counts
//! (fetch, sources, lives), and the inputs a dispatch round shares across its picks (base).

pub mod accounts;
pub mod base;
pub mod cli;
pub mod core;
pub mod fetch;
pub mod launch;
pub mod link;
pub mod lives;
pub mod park;
pub mod read;
pub mod report;
pub mod route;
pub mod setup;
pub mod sources;
pub mod textfile;
pub mod token;
pub mod usage;

/// claude-acct, for a tool of this crate to call in its own process.
pub const TOOL: crate::kept::Tool = crate::kept::Tool {
    name: "claude-acct",
    main: cli::run,
};
