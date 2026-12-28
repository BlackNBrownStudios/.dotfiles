//! fleet-sessions' front, all Rust: every verb is served in process (`sessions::verbs`), and
//! `--version` prints the crate's hash with `bash none`.

fn main() {
    fleet::front::main_native("fleet-sessions", fleet::sessions::verbs::main)
}
