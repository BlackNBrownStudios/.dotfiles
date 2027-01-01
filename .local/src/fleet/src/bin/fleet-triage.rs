//! fleet-triage's front: every verb is native (`store` is fleet-bench's ops, then `improve`, `retro`, `triage`).

fn main() {
    fleet::front::main_native("fleet-triage", fleet::triage::cli)
}
