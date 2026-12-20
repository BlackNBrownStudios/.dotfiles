//! fleet-dispatch's Rust side. The bash entry stays the tool until its phases land (P124 to P143 of
//! the port plan); each phase ports the functions of one call-depth band into this module and the
//! bash reaches them through `fleet-dispatch store <op>` (cli).

pub mod cli;
pub mod launch;
pub mod restore;
pub mod start;
pub mod trainee;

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

/// The bash entry's `say`: `fleet-dispatch: <text>` on stderr; SAY_QUIET=1 drops it, as it does there.
pub(crate) fn say(text: &str) {
    if std::env::var("SAY_QUIET").as_deref() != Ok("1") {
        eprintln!("fleet-dispatch: {text}");
    }
}
