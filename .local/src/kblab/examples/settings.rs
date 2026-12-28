//! The `settings` CLI built with this crate's tests: the fleet crate's binary of that name is not
//! built where they run, and `kblab setting` calls it (tests/setting_human.rs).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(fleet_tools::settings_cli::run(&args));
}
