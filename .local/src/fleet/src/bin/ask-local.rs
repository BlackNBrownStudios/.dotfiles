//! ask-local: the terminal client of the local model's gateway route. There is no bash tool behind
//! it, so `--version` says `bash none`. Its code: [`fleet::ask_local`].

fn main() {
    fleet::front::main_native("ask-local", fleet::ask_local::run)
}
