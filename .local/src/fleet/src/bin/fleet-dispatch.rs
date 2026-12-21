//! fleet-dispatch's front. `--version`, `store` (the ops its bash calls once a function is ported,
//! each listed in its dispatch module's OPS table and routed by dispatch::cli) and the verbs below
//! are native; every other call is the bash entry's, exec'd with the same arguments, so the bash
//! tool runs exactly as it did when the link pointed at it.
//!
//! `kit`, which a fleet worker answers for the dispatching machine, and `hosts`, whose read of the
//! last probe's snapshot is native and whose live read is the bash entry's (dispatch::worker,
//! dispatch::hosts).

use fleet::dispatch::{hosts, worker};

fn main() {
    fleet::front::main_with(
        "fleet-dispatch",
        fleet::dispatch::cli::run,
        &[("kit", worker::kit), ("hosts", hosts::verb)],
    )
}
