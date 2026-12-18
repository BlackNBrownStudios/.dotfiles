//! agent-queue's front. `--version`, `store` (the store core the bash wrappers call), `add`
//! (src/queue/add.rs) and the read verbs `mine`, `ask-holds` and `lock-miss` (src/queue/reads.rs) are
//! native; every other verb is the bash entry's, exec'd with the same arguments, so the bash tool runs
//! exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "agent-queue",
        fleet::queue::cli::run,
        &[
            ("add", fleet::queue::add::verb),
            ("mine", fleet::queue::reads::mine),
            ("ask-holds", fleet::queue::reads::ask_holds),
            ("lock-miss", fleet::queue::reads::lock_miss),
        ],
    )
}
