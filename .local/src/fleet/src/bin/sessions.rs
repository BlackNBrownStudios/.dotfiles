//! sessions: list, search and resume Claude sessions from the agent-facing registry. Its verbs: [`fleet::session_registry`].

fn main() {
    fleet::front::main_native("sessions", fleet::session_registry::main)
}
