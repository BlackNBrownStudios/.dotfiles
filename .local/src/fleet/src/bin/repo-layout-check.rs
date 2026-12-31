//! repo-layout-check's front, all Rust (`layout_check`).

fn main() {
    fleet::front::main_native("repo-layout-check", fleet::layout_check::main)
}
