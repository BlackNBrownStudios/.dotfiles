//! fleet-shepherd's front, all Rust: every verb is served in process (`shepherd::cli`), and
//! `--version` prints the crate's hash with `bash none`.

fn main() {
    fleet::front::main_native("fleet-shepherd", fleet::shepherd::cli::main)
}
