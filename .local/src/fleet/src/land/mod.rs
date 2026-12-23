//! agent-land's leaves: the reads over text and git that its old lib/core.sh did in bash (plumb):
//! whether an API error is a network one worth reading again, the line that says why a push was
//! refused, a timestamp's epoch, a checkout's origin owner and the worktree a branch is checked
//! out in; the cross-repo open-PR search its gates run before an item closes (open_prs); and the
//! forge adapter's PR reads and writes on GitHub and Forgejo (pr), over gh and agent-core's Forgejo
//! client; and a GitHub base's merge queue: the merge that enqueues and waits, the dequeue before a
//! push, the stall stamp (queue); the gh calls and check reads (checks); and the PR body lines the gates hold a landing to, its Review: and
//! Removed: lines (body); and `--outage`, the merge past a gate GitHub cannot run (outage); the gates a landing passes before it merges (gate); how long a verdict holds as the head moves (verdict); the landing itself for a caller in this crate (landing); and the human's yes on a protected file (protected). The bash reaches them through `agent-land store <op>` (cli), calls from the entry
//! and its libs.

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
mod verdict;
