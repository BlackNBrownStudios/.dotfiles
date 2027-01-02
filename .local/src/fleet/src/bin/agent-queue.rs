//! agent-queue: the agent work queue, all Rust ([`fleet_store::queue::front`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    // The queue is the layer below agent-ask, so this front is what connects the two.
    fleet_store::queue::asktool::connect(fleet::ask::forqueue::TOOL);
    fleet::front::main_native("agent-queue", fleet_store::queue::front::main)
}
