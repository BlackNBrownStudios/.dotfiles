//! fleet-triage's front. `--version`, `store` (fleet-bench's ops, which its bash calls) and `improve`
//! are native; retro and triage are the bash entry's, exec'd with the same arguments.

fn main() {
    fleet::front::main_with(
        "fleet-triage",
        fleet::bench::cli::run,
        &[("improve", fleet::triage::verb)],
    )
}
