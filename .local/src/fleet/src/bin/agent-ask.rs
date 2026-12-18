//! agent-ask: the human<->agent ask queue, all Rust ([`fleet::ask::cli`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("agent-ask", fleet::ask::cli::main)
}
