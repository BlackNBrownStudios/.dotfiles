//! agentctl-run: see [`fleet::run`].

fn main() {
    fleet::front::main_native("agentctl-run", fleet::run::main)
}
