//! fleet-bench's front. `--version`, `store` (the readers core.sh calls) and the verbs in
//! `bench::native::VERBS` (queue, requests, sources, sizes, startup, churn, inflow) are native; every
//! other verb is the bash entry's, exec'd with the same arguments, so the bash tool runs exactly as it
//! did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "fleet-bench",
        fleet::bench::cli::run,
        fleet::bench::native::VERBS,
    )
}
