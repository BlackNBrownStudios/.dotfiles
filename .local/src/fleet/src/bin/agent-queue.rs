//! agent-queue: the agent work queue, all Rust ([`fleet::queue::front`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("agent-queue", fleet::queue::front::main)
}
