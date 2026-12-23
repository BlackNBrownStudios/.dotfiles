//! agentctl-session-outcomes' front. `lessons`, `rework` and `backfill-harness` are the bash entry's,
//! exec'd with the same arguments, and read through `store`; every other verb is native
//! (`src/session_outcomes/`, and `src/outcome_rows/` for `worst`, `ran`, `ended` and `card`).

fn main() {
    fleet::front::main_with(
        fleet::session_outcomes::TOOL,
        fleet::session_outcomes::store,
        fleet::session_outcomes::VERBS,
    )
}
