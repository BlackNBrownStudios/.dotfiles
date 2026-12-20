//! agent-core: the CLI the shared bash libs call for logic that lives in Rust. One group per lib it
//! replaced, each its own module; `agent-core <group> <verb> ARGS`. There is no bash tool behind it,
//! so `--version` says `bash none`.

mod proof;
mod settings;
mod wake;

use std::io::Write;

use crate::EX_USAGE;

pub(crate) fn usage(msg: &str) -> i32 {
    eprintln!("agent-core: {msg} (groups: proof, settings, wake)");
    EX_USAGE
}

/// One group's verb; its exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((group, rest)) = args.split_first() else {
        return usage("no group");
    };
    let code = match group.as_str() {
        "proof" => proof::run(rest),
        "settings" => settings::run(rest),
        "wake" => wake::run(rest),
        g => usage(&format!("unknown group '{g}'")),
    };
    let _ = std::io::stdout().flush();
    code
}
