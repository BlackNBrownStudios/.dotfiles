//! fleet-dispatch's front. `--version` and `store` (the ops its bash calls once a function is
//! ported, each listed in its dispatch module's OPS table and routed by dispatch::cli) are native;
//! every other call is the bash entry's, exec'd with the same arguments, so the bash tool runs
//! exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main("fleet-dispatch", fleet::dispatch::cli::run)
}
