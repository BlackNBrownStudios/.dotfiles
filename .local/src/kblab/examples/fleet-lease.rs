//! `fleet-lease` built with this crate's tests, as examples/settings.rs is: its pin's human cases need a build that can name its caller
//! (tests/lease_human.rs).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(fleet_tools::lease::cli(&args));
}
