//! dotfiles-deploy's entry: native in fleet::deploy.
fn main() {
    fleet::front::main_native("dotfiles-deploy", fleet::deploy::cli)
}
