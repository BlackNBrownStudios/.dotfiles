//! agent-land's leaves: the reads over text and git that its old lib/core.sh did in bash (plumb):
//! whether an API error is a network one worth reading again, the line that says why a push was
//! refused, a timestamp's epoch, a checkout's origin owner and the worktree a branch is checked
//! out in; the cross-repo open-PR search its gates run before an item closes (open_prs); and the
//! forge adapter's PR reads and writes on GitHub and Forgejo (pr), over gh and agent-core's Forgejo
//! client; and a GitHub base's merge queue: the merge that enqueues and waits, the dequeue before a
//! push, the stall stamp (queue). The bash reaches them through `agent-land store <op>` (cli), one-line wrappers in the
//! entry and lib/forge.sh, until the steps that call them are ported. And fleet-dispatch's PR
//! verbs, native (dispatch/verbs.rs): adopt-prs, the owner item of a stranded or blocked PR
//! (adopt), and validate, a second agent's review of a PR head (validate), with what they reach
//! outside the crate (sys) and the workflow-scope tag a requeue stamps (scope).

#[cfg(feature = "front")]
pub mod adopt;
pub mod cli;
#[cfg(test)]
mod fake;
pub mod open_prs;
pub mod plumb;
pub mod pr;
pub mod queue;
pub mod scope;
pub mod sys;
pub mod validate;
