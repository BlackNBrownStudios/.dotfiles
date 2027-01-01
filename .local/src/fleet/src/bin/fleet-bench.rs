//! fleet-bench: every verb and store op is the library's (bench).

fn main() {
    fleet::front::main_native("fleet-bench", fleet::bench::main)
}
