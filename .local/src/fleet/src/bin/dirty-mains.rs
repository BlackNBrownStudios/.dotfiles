//! dirty-mains: see [`fleet::dirty::mains`].

fn main() {
    fleet::front::main_native("dirty-mains", fleet::dirty::mains::run)
}
