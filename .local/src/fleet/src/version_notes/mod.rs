//! A frozen project version note and what a roll owes it: `notes-roll` cuts the version through
//! `notes projects --release` behind the tag guard and appends the agent changelog ([`roll`]), and
//! `notes-version-summary` writes the plain-ASCII summary block a local model drafts ([`summary`]).
//! The registry and tag reads are release-state's ([`crate::release_state`]); `notes`,
//! `agent-usage`, `agentctl-run` and `schedules-sync` run as programs.

pub mod roll;
pub mod summary;

use crate::release_state::facts::quiet;

/// `notes --profile <p> projects`: one `name<TAB>summary path<TAB>...` row a project.
fn projects(profile: &str) -> String {
    quiet("notes", &["--profile", profile, "projects"]).1
}
