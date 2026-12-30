//! fleet-assess: is this machine overloaded, by whom ([`fleet::assess::cli`]).

fn main() {
    fleet::front::main_native("fleet-assess", fleet::assess::cli)
}
