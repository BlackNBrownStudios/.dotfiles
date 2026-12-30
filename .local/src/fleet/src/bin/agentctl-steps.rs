//! agentctl-steps: run one runner's steps in order, each with its own outcome, then the runner's. There is no
//! bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::steps`].

fn main() {
    fleet::front::main_native("agentctl-steps", fleet::steps::main)
}
