//! agent-land's front. `--version` and `store` (the reads its old lib/core.sh did: net errors,
//! a push refusal's line, epochs, origin owners, branch worktrees) are native; every other call is
//! the bash entry's, exec'd with the same arguments, so the bash tool runs exactly as it did when
//! the link pointed at it.

fn main() {
    fleet::front::main("agent-land", fleet::land::cli::run)
}
