//! settings: every operator-tunable setting, and the one way to override one without a PR
//! (`fleet::settings_cli`).

fn main() {
    fleet::front::main_native("settings", fleet::settings_cli::run)
}
