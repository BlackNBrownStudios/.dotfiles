//! release-state, all of it: `refresh` probes the targets and writes the snapshot (refresh), the
//! read verbs answer from it and from git (`provenance`, `changelog`, `released`, `merged` in verbs,
//! `show` and `check` in view). The registry reads are scope, the tag and version rules (agent-core release's too) are tags, the
//! provenance rule is prov, an untagged project's changelog is board, and what refresh adds to its rows is facts and links. version is what a
//! project shipped and what owns its version number, which fleet-bench's release link reads. hub answers hub-core's JSON reads in its process.

mod board;
pub(crate) mod facts;
pub mod hub;
mod links;
pub mod prov;
mod refresh;
pub mod scope;
pub mod tags;
pub mod verbs;
pub mod version;
mod view;

pub use verbs::VERBS;

/// The first day of the release notes when RELEASE_NOTES_SINCE is unset: the day each new release tag
/// started getting its own lab version note (agentctl-wave-roll); an older tag with none is history.
pub const RELEASE_NOTES_SINCE: &str = "2026-11-11";

/// `release-state <verb> [args...]`; `-h`, `--help` and `help` print the usage, anything else
/// unknown prints it and exits 2.
pub fn cli(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return verbs::usage(2);
    };
    if matches!(verb.as_str(), "-h" | "--help" | "help") {
        return verbs::usage(0);
    }
    match VERBS.iter().find(|(name, _)| name == verb) {
        Some((_, run)) => run(rest),
        None => verbs::usage(2),
    }
}
