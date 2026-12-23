//! release-state's Rust side: the four read verbs (`provenance`, `changelog`, `released`,
//! `merged`) run native behind its front (verbs), and the bash entry keeps refresh, show and check,
//! calling `release-state provenance` for the provenance word. The registry reads are scope, the
//! git-release.sh rules the verbs need are tags, and the provenance rule is prov. version is what a
//! project shipped and what owns its version number, which fleet-bench's release link reads.

pub mod prov;
pub mod scope;
pub mod tags;
pub mod verbs;
pub mod version;

pub use verbs::VERBS;

/// release-state has no store ops: `store` is a usage error, as any other unknown verb is.
pub fn store(_args: &[String]) -> i32 {
    eprintln!("release-state: store has no ops");
    2
}
