//! fleet-dispatch's front. `--version`, `store` (the ops its bash calls once a function is ported,
//! each listed in its dispatch module's OPS table and routed by dispatch::cli) and the verbs below
//! are native; every other call is the bash entry's, exec'd with the same arguments, so the bash
//! tool runs exactly as it did when the link pointed at it.
//!
//! `kit`, which a fleet worker answers for the dispatching machine, and `hosts`, whose read of the
//! last probe's snapshot is native and whose live read is the bash entry's (dispatch::worker,
//! dispatch::hosts).

use fleet::dispatch::{canary, direct, hosts, ladder, rollup_pass, runend, worker};

fn main() {
    fleet::front::main_with(
        "fleet-dispatch",
        fleet::dispatch::cli::run,
        &[
            ("kit", worker::kit),
            ("hosts", hosts::verb),
            ("provider-holds", ladder::provider_holds_verb),
            ("run-log", ladder::run_log_verb),
            ("run-result", ladder::run_result_verb),
            ("canary-close", canary::canary_close_verb),
            ("item-end", runend::item_end_verb),
            ("record-end", runend::record_end_verb),
            ("rollup", rollup_pass::rollup_verb),
            ("direct-land", direct::direct_land_verb),
        ],
    )
}
