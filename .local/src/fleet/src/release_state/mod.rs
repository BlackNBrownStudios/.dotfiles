//! release-state, all of it: `refresh` probes the targets and writes the snapshot (refresh), the
//! read verbs answer from it and from git (`provenance`, `changelog`, `released`, `merged` in verbs,
//! `show` and `check` in view). The registry reads are scope, the git-release.sh rules the verbs need are tags, the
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
