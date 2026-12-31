//! fleet-triage's front. `--version`, `store` (fleet-bench's ops, which its bash calls), `improve`
//! and `retro` are native; triage is the bash entry's, exec'd with the same arguments.

fn main() {
    fleet::front::main_with(
        "fleet-triage",
        fleet::bench::cli::run,
        &[
            ("improve", fleet::triage::verb),
            ("retro", fleet::triage::retro),
        ],
    )
}
