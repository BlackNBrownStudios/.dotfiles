//! fleet-bench's front. `--version` and `store` (the readers core.sh calls: the newest outcome
//! line of each session) are native, and so are the verbs listed here, which run after a skew check;
//! every other verb is the bash entry's, exec'd with the same arguments, so the bash tool runs
//! exactly as it did when the link pointed at it.

use fleet::bench::forecast_verbs as verbs;

fn main() {
    fleet::front::main_with(
        "fleet-bench",
        fleet::bench::cli::run,
        &[
            ("waits", verbs::waits_verb),
            ("flow", verbs::flow_verb),
            ("vs", verbs::vs_verb),
        ],
    )
}
