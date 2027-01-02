//! agent-core: the CLI the shared bash libs and hooks call for logic that lives in Rust. One group per
//! lib or hook it replaced, each its own module; `agent-core <group> <verb> ARGS`. There is no bash tool behind it,
//! so `--version` says `bash none`. A write to a closed pipe stops a listing quietly with exit 0, as
//! `head` expects.

pub(crate) mod ai_sync;
mod audit;
mod autopull;
mod bins;
mod blind;
mod budget;
mod build;
mod calls;
mod capabilities;
mod checkout;
mod compact;
mod conf;
mod context_guard;
mod dispatch_wake;
mod factory;
mod fleet_pulse;
mod forge;
mod git_release;
mod hosts;
mod judge;
mod lab;
mod machine_mode;
mod merge_proof;
mod plans;
mod pr_ci;
pub(crate) mod project;
mod prom;
mod prompt;
mod proof;
mod sandbox;
mod seglog;
mod session;
pub(crate) mod settings;
pub mod state;
mod store;
pub mod telemetry;
mod wake;
mod wt;

use std::io::Write;

use fleet_base::EX_USAGE;

pub(crate) fn usage(msg: &str) -> i32 {
    eprintln!(
        "agent-core: {msg} (groups: ai-sync, audit, autopull, bins, blind, budget, build, calls, capabilities, checkout, compact, conf, context-guard, dispatch-wake, factory, fleet-pulse, forge, git-release, hosts, judge, lab, machine-mode, merge-proof, plans, pr-ci, project, prom, prompt, proof, sandbox, seglog, live, transcript, state, settings, store, telemetry, wake, wt)"
    );
    EX_USAGE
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
        "autopull" => autopull::run(rest),
        "bins" => bins::run(rest),
        "blind" => blind::run(rest),
        "budget" => budget::run(rest),
        "build" => build::run(rest),
        "calls" => calls::run(rest),
        "capabilities" => capabilities::run(rest),
        "checkout" => checkout::run(rest),
        "compact" => compact::run(rest),
        "conf" => conf::run(rest),
        "context-guard" => context_guard::run(rest),
        "dispatch-wake" => dispatch_wake::run(rest),
        "factory" => factory::run(rest),
        "fleet-pulse" => fleet_pulse::run(rest),
        "git-release" => git_release::run(rest),
        "hosts" => hosts::run(rest),
        "judge" => judge::run(rest),
        "lab" => lab::run(rest),
        "machine-mode" => machine_mode::run(rest),
        "merge-proof" => merge_proof::run(rest),
        "plans" => plans::run(rest),
        "forge" => forge::run(rest),
        "pr-ci" => pr_ci::run(rest),
        "project" => project::run(rest),
        "prom" => prom::run(rest),
        "prompt" => prompt::run(rest),
        "proof" => proof::run(rest),
        "sandbox" => sandbox::run(rest),
        "seglog" => seglog::run(rest),
        "live" => session::live(rest),
        "transcript" => session::transcript(rest),
        "state" => state::run(rest),
        "settings" => settings::run(rest),
        "ai-sync" => ai_sync::run(rest),
        "store" => store::run(rest),
        "telemetry" => telemetry::run(rest),
        "wake" => wake::run(rest),
        "wt" => wt::run(rest),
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
        assert_eq!(code(&["dispatch-wake"]), EX_USAGE);
        assert_eq!(code(&["dispatch-wake", "wake"]), EX_USAGE);
        assert_eq!(
            code(&["dispatch-wake", "worker", "hp", "x", "why"]),
            EX_USAGE
        );
        assert_eq!(code(&["hosts"]), EX_USAGE);
        assert_eq!(code(&["build"]), EX_USAGE);
        assert_eq!(code(&["hosts", "ref"]), EX_USAGE);
        assert_eq!(code(&["pr-ci"]), EX_USAGE);
        assert_eq!(code(&["pr-ci", "verdict"]), EX_USAGE);
        assert_eq!(code(&["pr-ci", "ci", "extra"]), EX_USAGE);
        assert_eq!(code(&["merge-proof"]), EX_USAGE);
        assert_eq!(code(&["merge-proof", "ref"]), EX_USAGE);
        assert_eq!(code(&["merge-proof", "bogus", "."]), EX_USAGE);
        assert_eq!(code(&["prom"]), EX_USAGE);
        assert_eq!(code(&["prom", "q"]), EX_USAGE);
        assert_eq!(code(&["prom", "range", "up", "1", "2"]), EX_USAGE);
        assert_eq!(code(&["telemetry"]), EX_USAGE);
        assert_eq!(code(&["telemetry", "env", "extra"]), EX_USAGE);
        assert_eq!(code(&["telemetry", "launch-env"]), EX_USAGE);
        assert_eq!(code(&["telemetry", "launch-env", "on", "dir"]), EX_USAGE);
        assert_eq!(code(&["plans"]), EX_USAGE);
        assert_eq!(code(&["plans", "tidy"]), EX_USAGE);
        assert_eq!(code(&["compact", "bogus"]), EX_USAGE);
        assert_eq!(code(&["context-guard", "extra"]), EX_USAGE);
        assert_eq!(code(&["project"]), EX_USAGE);
        assert_eq!(code(&["project", "slug"]), EX_USAGE);
        assert_eq!(code(&["live"]), EX_USAGE);
        assert_eq!(code(&["wt"]), EX_USAGE);
        assert_eq!(code(&["wt", "landed"]), EX_USAGE);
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
        assert_eq!(code(&["lab"]), EX_USAGE);
        assert_eq!(code(&["lab", "fields"]), EX_USAGE);
        assert_eq!(code(&["lab", "head-tag", "page"]), EX_USAGE);
        assert_eq!(code(&["lab", "splice", "file", "start"]), EX_USAGE);
        assert_eq!(code(&["store"]), EX_USAGE);
        assert_eq!(code(&["store", "dir", "holds", "--write"]), EX_USAGE);
        assert_eq!(code(&["prom", "publish"]), EX_USAGE);
    }
}
