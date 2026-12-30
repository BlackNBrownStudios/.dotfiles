//! project-stage-check's front, all Rust (`stage_check`); the Check cells it judges stay shell.

fn main() {
    fleet::front::main_native("project-stage-check", fleet::stage_check::main)
}
