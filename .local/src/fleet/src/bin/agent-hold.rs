//! agent-hold: the fleet-wide pause on a shared resource, held as state, all Rust ([`fleet::hold::main`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("agent-hold", fleet::hold::main)
}
