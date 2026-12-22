//! agent-usage's front: usage::VERBS run natively; the bash entry serves the remaining commands.

fn main() {
    fleet::front::main_with("agent-usage", fleet::usage::store, fleet::usage::VERBS)
}
