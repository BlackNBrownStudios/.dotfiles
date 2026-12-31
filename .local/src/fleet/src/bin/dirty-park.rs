//! dirty-park: see [`fleet::dirty::park`].

fn main() {
    fleet::front::main_native("dirty-park", fleet::dirty::park::run)
}
