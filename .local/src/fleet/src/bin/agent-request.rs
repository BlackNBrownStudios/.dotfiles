//! agent-request: see [`fleet::request`].

fn main() {
    fleet::front::main_native("agent-request", fleet::request::main)
}
