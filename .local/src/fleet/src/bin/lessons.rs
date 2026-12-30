//! lessons: read, rank and rewrite the lessons files, all Rust ([`fleet::lessons::cli`]).

fn main() {
    fleet::front::main_native("lessons", fleet::lessons::cli)
}
