//! fleet-shepherd's front. `--version` and `store` (the core the bash entry and its check and pass
//! libs call: the lease, the log, say and the acting samples) are native; every other verb is the
//! bash entry's, exec'd with the same arguments, so the bash tool runs exactly as it did when the
//! link pointed at it.

fn main() {
    fleet::front::main("fleet-shepherd", fleet::shepherd::cli::run)
}
