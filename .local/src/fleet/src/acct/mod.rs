//! claude-acct in Rust. The core (which account a process runs under, the claudes that are live, an
//! account's email) and the gateway and route probes (route) the bash libs reach through
//! `claude-acct store <op>` (cli); the launch verbs (pick, run, scope, link, plans-store, the token
//! verbs, setup-token, check tokens) and the park verbs (park, unpark, move, cancel-ci, trust) the
//! binary serves before the bash front (launch); the report computations (status, room, check, textfile,
//! cost, models and the gateway snapshot over usage rows) behind the same `store` ops (report); the
//! source readers (Claude's rate-limit headers, a LiteLLM budget, Codex's rollouts; read) and the
//! usage pass over them, its caches and the live counts (`store usage`, `sources`, `fetch-source`,
//! `session-rate`, `alert-ready`; fetch, sources, lives).

pub mod accounts;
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
