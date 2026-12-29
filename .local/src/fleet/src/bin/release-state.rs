//! release-state: every verb, `refresh` among them, is native (release_state::cli).

fn main() {
    fleet::front::main_native("release-state", fleet::release_state::cli)
}
