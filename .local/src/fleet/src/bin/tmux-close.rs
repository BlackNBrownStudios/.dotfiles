//! tmux-close: the tmux worlds front, all Rust ([`fleet::tmx::close`]).

fn main() {
    fleet::front::main_native("tmux-close", fleet::tmx::close::run)
}
