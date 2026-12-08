//! claude-acct's core: which account a process runs under, the claudes that are live, an account's
//! email. The bash libs reach it through `claude-acct store <op>` (cli) until the verbs that call
//! it are ported.

pub mod cli;
pub mod core;
