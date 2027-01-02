//! phone-bins: native in full (phone::run_bins). Builds the phone's binaries on a fleet host and writes them as a tar.

fn main() {
    fleet::front::main_native("phone-bins", fleet::phone::run_bins)
}
