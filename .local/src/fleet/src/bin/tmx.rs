//! tmx: the tmux worlds front, all Rust ([`fleet::tmx`]).

fn main() {
    fleet::front::main_native("tmx", fleet::tmx::run)
}
