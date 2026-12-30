//! ask-local: native in full (ask_local::cli), with no bash entry.

fn main() {
    fleet::front::main_native("ask-local", fleet::ask_local::cli)
}
