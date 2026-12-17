//! fleet-sessions's front. `--version` and `store` (the core the bash libs call: the agent
//! browsers' reap, the git and forge helpers, the PR-queue reads) are native; every other verb is
//! the bash entry's, exec'd with the same arguments, so the bash tool runs exactly as it did when
//! the link pointed at it.

fn main() {
    fleet::front::main("fleet-sessions", fleet::sessions::cli::run)
}
