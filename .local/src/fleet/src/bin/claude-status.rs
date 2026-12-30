//! claude-status's entry: the tmux status bar's agents segment, native (claude_status).
fn main() {
    fleet::front::main_native("claude-status", fleet::claude_status::cli)
}
