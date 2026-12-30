//! ci-lost-runner's front, all Rust (`lost_runner`).

fn main() {
    fleet::front::main_native("ci-lost-runner", fleet::lost_runner::main)
}
