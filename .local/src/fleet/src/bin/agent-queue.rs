//! agent-queue's front. `--version`, `store` (the store core the bash wrappers call, no user verb
//! but `lock-miss`) and `add` (src/queue/add.rs) are native; every other verb is the bash entry's,
//! exec'd with the same arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "agent-queue",
        fleet::queue::cli::run,
        &[("add", fleet::queue::add::verb)],
    )
}
