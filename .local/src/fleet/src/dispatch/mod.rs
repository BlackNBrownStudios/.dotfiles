//! fleet-dispatch's Rust side. The bash entry stays the tool until its phases land (P124 to P143 of
//! the port plan); each phase ports the functions of one call-depth band into this module and the
//! bash reaches them through `fleet-dispatch store <op>` (cli), so the front exists before any op.
pub mod cli;
pub mod held;
pub mod ledgers;
pub mod pass_log;
pub mod starve;
pub mod verdicts;
