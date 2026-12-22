//! fleet-dispatch's Rust side. The bash entry stays the tool until its phases land (P124 to P143 of
//! the port plan); each phase ports the functions of one call-depth band into this module and the
//! bash reaches them through `fleet-dispatch store <op>` (cli); a verb whose bash is gone runs
//! native, listed in verbs. Two PR verbs: adopt-prs, the owner item of a stranded or blocked PR
//! (adopt), and validate, a second agent's review of a PR head (validate), with the workflow-scope
//! tag a requeue stamps (scope); the ladder's verbs (ladder, canary, runend, rollup_pass, direct).
//! What the verbs reach outside the crate is sys.

pub mod active;
#[cfg(feature = "front")]
pub mod adopt;
pub mod board;
pub mod canary;
#[cfg(feature = "front")]
pub mod candidates;
pub mod cli;
#[cfg(feature = "front")]
pub mod covered;
pub mod direct;
pub mod events;
pub mod held;
pub mod hop;
pub mod hosts;
#[cfg(feature = "front")]
pub mod kick;
pub mod ladder;
pub mod launch;
pub mod ledgers;
pub mod locks;
pub mod lost;
pub(crate) mod op;
pub mod pace;
pub mod pass_log;
pub mod rank;
pub mod reads;
pub mod records;
pub mod restore;
pub mod resume;
pub mod rollup;
pub mod rollup_pass;
pub mod rowfacts;
pub mod runend;
pub mod runnow;
pub mod scope;
pub mod start;
pub mod startrows;
pub mod starve;
#[cfg(feature = "front")]
pub mod stats;
pub mod status;
#[cfg(feature = "front")]
pub mod suggest;
pub mod sys;
pub mod trainee;
pub mod validate;
#[cfg(feature = "front")]
pub mod verbs;
pub mod verdicts;
pub mod walk;
pub mod walkload;
pub mod worker;

use crate::json::Value;

/// A value as `$(jq -r ...)` hands it to bash: a string raw, anything else as compact JSON, with
/// the trailing newlines command substitution strips.
pub(crate) fn shell_text(v: &Value) -> String {
    v.text().trim_end_matches('\n').to_string()
}

/// `$(jq -r '.key // empty')`: the key's text when jq reads it as true, else nothing.
pub(crate) fn key_text(it: &Value, key: &str) -> String {
    let v = it.at(key);
    if v.truthy() {
        shell_text(v)
    } else {
        String::new()
    }
}
