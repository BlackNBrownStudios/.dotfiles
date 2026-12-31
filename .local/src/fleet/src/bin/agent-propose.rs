//! agent-propose: what an analysis stream proposes to the human, and the one writer of its store, all Rust ([`fleet::propose::main`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("agent-propose", fleet::propose::main)
}
