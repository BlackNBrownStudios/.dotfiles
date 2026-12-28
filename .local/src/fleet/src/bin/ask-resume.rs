//! ask-resume: runs the resume of an answered ask, all Rust ([`fleet::ask::resume::main`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("ask-resume", fleet::ask::resume::main)
}
