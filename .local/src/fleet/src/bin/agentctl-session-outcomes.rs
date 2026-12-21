//! agentctl-session-outcomes' front. `headless-rows`, `transcript-reads` and `store` (the reads `run`
//! and `backfill-harness` make: outcomes) are native; every other verb is the bash entry's, exec'd with
//! the same arguments.

fn main() {
    fleet::front::main_with(
        fleet::outcomes::TOOL,
        fleet::outcomes::store,
        fleet::outcomes::VERBS,
    )
}
