//! phone-setup: native in full (phone::run_setup). The setup questions, asked on the phone in Termux.

fn main() {
    fleet::front::main_native("phone-setup", fleet::phone::run_setup)
}
