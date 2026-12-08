//! agent-queue's front. `--version` and `store` (the store core the bash wrappers call, no user
//! verb but `lock-miss`) are native; every other verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main("agent-queue", fleet::queue::cli::run)
}
