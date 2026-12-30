//! fleet-node, all Rust: sign-in and ready checks for a fleet machine (`fleet::node`).

fn main() {
    fleet::front::main_native("fleet-node", fleet::node::run_cli)
}
