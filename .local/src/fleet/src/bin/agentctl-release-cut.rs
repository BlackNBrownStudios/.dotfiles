//! agentctl-release-cut: dispatch a project's cut workflow when its window says so ([`fleet::release_cut::cli`]).

fn main() {
    fleet::front::main_native("agentctl-release-cut", fleet::release_cut::cli)
}
