//! ask-sweep: files rows for the asks that fell off a wound-down session, all Rust ([`fleet::ask::sweep::main`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("ask-sweep", fleet::ask::sweep::main)
}
