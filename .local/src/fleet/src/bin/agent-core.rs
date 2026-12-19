//! agent-core: the CLI over agent-core's session and state-document reads that bash tools call, so
//! each rule lives once, in the crate. There is no bash tool behind it, so `--version` says `bash
//! none`. Its verbs: [`fleet::core_cli`].

fn main() {
    fleet::front::main_native("agent-core", fleet::core_cli::run)
}
