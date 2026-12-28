//! agentctl-session-outcomes, native in full: `src/session_outcomes/`, and `src/outcome_rows/` for
//! `worst`, `ran`, `ended` and `card`.

fn main() {
    fleet::front::main_native(fleet::session_outcomes::TOOL, fleet::session_outcomes::cli)
}
