//! agent-usage's front. `session`, `rows`, `rollup`, `changelog`, `backfill` and `tokens` are native
//! (usage::VERBS); every other call is the bash entry's, exec'd with the same arguments.

fn main() {
    fleet::front::main_with("agent-usage", fleet::usage::store, fleet::usage::VERBS)
}
