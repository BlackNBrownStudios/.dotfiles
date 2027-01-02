//! `agent-core` built with this crate's tests, as examples/settings.rs is: the failover drill asks it who runs the drill
//! (tests/lease_human.rs).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(fleet_tools::core_cli::run(&args));
}
