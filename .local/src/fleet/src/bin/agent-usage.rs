//! agent-usage: native in full (usage::cli), with no bash entry.

fn main() {
    fleet::front::main_native("agent-usage", fleet::usage::cli)
}
