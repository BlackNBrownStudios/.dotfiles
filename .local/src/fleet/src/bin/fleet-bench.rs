//! fleet-bench's front. `--version`, `store` (the readers core.sh calls: the newest outcome line of
//! each session) and `canary` (bench/canary_cmd) are native; every other verb is the bash entry's,
//! exec'd with the same arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "fleet-bench",
        fleet::bench::cli::run,
        &[("canary", fleet::bench::canary_cmd::verb)],
    )
}
