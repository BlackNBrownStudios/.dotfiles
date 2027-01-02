//! sessions: list, search and resume Claude sessions from the agent-facing registry. Its verbs: [`fleet::stop_hook::sessions`].

fn main() {
    fleet::front::main_native("sessions", fleet::stop_hook::sessions)
}
