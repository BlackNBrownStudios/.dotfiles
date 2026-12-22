//! agent-core: the CLI the shared bash libs call for logic that lives in Rust. One group per lib it
//! replaced, each its own module; `agent-core <group> <verb> ARGS`. There is no bash tool behind it,
//! so `--version` says `bash none`. A write to a closed pipe stops a listing quietly with exit 0, as
//! `head` expects.

mod audit;
mod budget;
mod calls;
mod capabilities;
mod hosts;
mod judge;
mod machine_mode;
pub(crate) mod pick;
mod pr_ci;
mod project;
mod prom;
mod proof;
mod run_types;
mod session;
mod settings;
pub mod state;
mod telemetry;
mod wake;

use std::io::Write;

use crate::EX_USAGE;

pub(crate) fn usage(msg: &str) -> i32 {
    eprintln!(
        "agent-core: {msg} (groups: audit, budget, calls, capabilities, hosts, judge, machine-mode, pick, pr-ci, project, prom, proof, run-types, live, transcript, state, settings, telemetry, wake)"
    );
    EX_USAGE
}

/// All of stdin as text, bytes that are not UTF-8 replaced (as `$(cat)` keeps them); an
/// unreadable stdin reads as empty.
pub(crate) fn stdin() -> String {
    use std::io::Read;
    let mut b = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// Print each line, stopping quietly when the reader has gone.
pub(crate) fn print_lines<I: IntoIterator<Item = String>>(lines: I) -> i32 {
    let mut out = std::io::stdout().lock();
    for l in lines {
        if writeln!(out, "{l}").is_err() {
            return 0;
        }
    }
    let _ = out.flush();
    0
}

/// One group's verb; its exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((group, rest)) = args.split_first() else {
        return usage("no group");
    };
    let code = match group.as_str() {
        "audit" => audit::run(rest),
        "budget" => budget::run(rest),
        "calls" => calls::run(rest),
        "capabilities" => capabilities::run(rest),
        "hosts" => hosts::run(rest),
        "judge" => judge::run(rest),
        "machine-mode" => machine_mode::run(rest),
        "pick" => pick::run(rest),
        "pr-ci" => pr_ci::run(rest),
        "project" => project::run(rest),
        "prom" => prom::run(rest),
        "proof" => proof::run(rest),
        "run-types" => run_types::run(rest),
        "live" => session::live(rest),
        "transcript" => session::transcript(rest),
        "state" => state::run(rest),
        "settings" => settings::run(rest),
        "telemetry" => telemetry::run(rest),
        "wake" => wake::run(rest),
        g => usage(&format!("unknown group '{g}'")),
    };
    let _ = std::io::stdout().flush();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), EX_USAGE);
        assert_eq!(code(&["bogus"]), EX_USAGE);
        assert_eq!(code(&["hosts"]), EX_USAGE);
        assert_eq!(code(&["hosts", "ref"]), EX_USAGE);
        assert_eq!(code(&["pick"]), EX_USAGE);
        assert_eq!(code(&["pr-ci"]), EX_USAGE);
        assert_eq!(code(&["pr-ci", "verdict"]), EX_USAGE);
        assert_eq!(code(&["pr-ci", "ci", "extra"]), EX_USAGE);
        assert_eq!(code(&["prom"]), EX_USAGE);
        assert_eq!(code(&["prom", "q"]), EX_USAGE);
        assert_eq!(code(&["prom", "range", "up", "1", "2"]), EX_USAGE);
        assert_eq!(code(&["telemetry"]), EX_USAGE);
        assert_eq!(code(&["telemetry", "attr"]), EX_USAGE);
        assert_eq!(code(&["telemetry", "launch-env", "maybe"]), EX_USAGE);
        assert_eq!(code(&["project"]), EX_USAGE);
        assert_eq!(code(&["project", "slug"]), EX_USAGE);
        assert_eq!(code(&["live"]), EX_USAGE);
        assert_eq!(code(&["live", "ids", "extra"]), EX_USAGE);
        assert_eq!(code(&["state", "rows", "f"]), EX_USAGE);
        assert_eq!(code(&["state", "rows", "f", "x"]), EX_USAGE);
        assert_eq!(code(&["state", "refresh", "f", "x"]), EX_USAGE);
        assert_eq!(code(&["transcript"]), EX_USAGE);
        assert_eq!(code(&["budget"]), EX_USAGE);
        assert_eq!(code(&["budget", "batch", "n", "many"]), EX_USAGE);
        assert_eq!(code(&["budget", "batch-note", "n", "maybe", "1"]), EX_USAGE);
        assert_eq!(code(&["calls", "record", "claude", "", "x", "0"]), EX_USAGE);
        assert_eq!(code(&["calls", "session", "n"]), EX_USAGE);
        assert_eq!(code(&["judge", "work-level", "p"]), EX_USAGE);
        assert_eq!(
            code(&["judge", "langfuse-events", "c", "now", "0"]),
            EX_USAGE
        );
    }
}
