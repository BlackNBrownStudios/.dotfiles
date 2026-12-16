//! fleet-bench's front. `--version` and `store` (the readers core.sh calls: the newest outcome
//! line of each session) are native; every verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main("fleet-bench", fleet::bench::cli::run)
}
