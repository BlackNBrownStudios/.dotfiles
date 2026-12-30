//! git-store-fsck's front, all Rust (`store_fsck`).

fn main() {
    fleet::front::main_native("git-store-fsck", fleet::store_fsck::main)
}
