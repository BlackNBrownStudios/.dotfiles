//! fleet-lease: the one machine that runs the fleet's singleton lanes ([`fleet::lease::cli`]).

fn main() {
    fleet::front::main_native("fleet-lease", fleet::lease::cli)
}
