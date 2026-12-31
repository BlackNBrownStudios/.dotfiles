//! machine-mode: how much of the machine the fleet may use, by the clock or by hand
//! (`fleet::machine_mode_cli`).

fn main() {
    fleet::front::main_native("machine-mode", fleet::machine_mode_cli::run)
}
