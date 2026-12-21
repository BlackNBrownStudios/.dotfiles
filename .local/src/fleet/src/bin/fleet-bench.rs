//! fleet-bench's front. `--version` and `store` (the readers core.sh calls: the newest outcome
//! line of each session) are native, and so are the verbs bench::verbs lists (canary, findings,
//! flow, health, loop, respond, vs, waits); every other verb is the bash entry's, exec'd with the
//! same arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "fleet-bench",
        fleet::bench::cli::run,
        &fleet::bench::verbs::VERBS,
    )
}
