//! agent-land's leaves: the reads over text and git that its old lib/core.sh did in bash (plumb):
//! whether an API error is a network one worth reading again, the line that says why a push was
//! refused, a timestamp's epoch, a checkout's origin owner and the worktree a branch is checked
//! out in. The bash reaches them through `agent-land store <op>` (cli), one-line wrappers in the
//! entry, until the steps that call them are ported.

pub mod cli;
pub mod plumb;
