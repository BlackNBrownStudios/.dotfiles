//! agent-core: the CLI the shared bash libs call for logic that lives in Rust. One group per lib it
//! replaced, each its own module; `agent-core <group> <verb> ARGS`. There is no bash tool behind it,
//! so `--version` says `bash none`.

mod proof;

use std::io::Write;

/// The usage error (sysexits EX_USAGE).
pub(crate) const EX_USAGE: i32 = 64; // mechanism: the sysexits code, an exit contract

pub(crate) fn usage(msg: &str) -> i32 {
    eprintln!("agent-core: {msg} (groups: proof)");
    EX_USAGE
}

/// One group's verb; its exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((group, rest)) = args.split_first() else {
        return usage("no group");
    };
    let code = match group.as_str() {
        "proof" => proof::run(rest),
        g => usage(&format!("unknown group '{g}'")),
    };
    let _ = std::io::stdout().flush();
    code
}
