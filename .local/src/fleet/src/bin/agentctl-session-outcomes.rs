//! agentctl-session-outcomes' front. `worst`, `ran`, `ended` and `card` (`src/outcome_rows/`),
//! `headless-rows`, `transcript-reads` and `store` (the reads `run` and `backfill-harness` make:
//! outcomes) are native; every other verb is the bash entry's, exec'd with the same arguments.

fn main() {
    fleet::front::main_with(
        fleet::session_outcomes::TOOL,
        fleet::session_outcomes::store,
        fleet::session_outcomes::VERBS,
    )
}
