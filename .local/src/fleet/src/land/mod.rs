//! agent-land: the landing itself (run) and the gates it passes before it merges (gate), over its reads and writes of the
//! forge. Small reads over text and git (plumb); the cross-repo open-PR search the gates run before an item closes
//! (open_prs); the PR reads and writes on GitHub and Forgejo (pr), over gh and agent-core's Forgejo client; a GitHub
//! base's merge queue (queue), and the forced merge past a stuck one (unjam); the gh calls and check reads (checks); the PR body lines a landing is held to and its
//! after-merge steps (body); `--outage`, the merge past a gate GitHub cannot run (outage); how long a verdict holds as
//! the head moves (verdict); the human's yes on a protected file (protected). `cli` is the command line and the `store`
//! ops; `landing` is a landing for a caller in this crate.

pub mod body;
pub mod checks;
pub mod cli;
#[cfg(test)]
mod fake;
pub mod gate;
pub mod landing;
pub mod open_prs;
pub mod outage;
pub mod plumb;
pub mod pr;
pub mod protected;
pub mod queue;
mod run;
pub mod stage;
pub mod stage_finish;
mod stage_limit;
pub mod stage_route;
mod unjam;
mod verdict;
