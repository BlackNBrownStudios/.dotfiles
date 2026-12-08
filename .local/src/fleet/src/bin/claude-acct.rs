//! claude-acct's front. `--version` and `store` (the core the bash libs call: a process's account,
//! gateway and the live claudes, an account's email) are native; every other verb is the bash
//! entry's, exec'd with the same arguments, so the bash tool runs exactly as it did when the link
//! pointed at it.

fn main() {
    fleet::front::main("claude-acct", fleet::acct::cli::run)
}
