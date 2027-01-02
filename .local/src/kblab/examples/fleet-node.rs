//! `fleet-node` built with this crate's tests, as examples/settings.rs is: it runs the failover drill
//! (tests/lease_human.rs).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(fleet_tools::node::run_cli(&args));
}
