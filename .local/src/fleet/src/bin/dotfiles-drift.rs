//! dotfiles-drift's entry: native in fleet::deploy.
fn main() {
    fleet::front::main_native("dotfiles-drift", fleet::deploy::drift::cli)
}
