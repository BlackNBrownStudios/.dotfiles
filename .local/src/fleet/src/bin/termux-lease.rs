//! termux-lease: native in full (termux_lease::run), with no bash entry; it runs on the phone, which phone-bins builds
//! it for.

fn main() {
    fleet::front::main_native("termux-lease", fleet::termux_lease::run)
}
