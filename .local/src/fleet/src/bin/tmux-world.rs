//! tmux-world: the tmux worlds front, all Rust ([`fleet::tmx::worlds`]).

fn main() {
    fleet::front::main_native("tmux-world", fleet::tmx::worlds::run)
}
