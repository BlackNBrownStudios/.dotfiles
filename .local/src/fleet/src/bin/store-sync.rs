//! store-sync: see [`fleet::store_sync`].

fn main() {
    fleet::front::main_native("store-sync", fleet::store_sync::run)
}
