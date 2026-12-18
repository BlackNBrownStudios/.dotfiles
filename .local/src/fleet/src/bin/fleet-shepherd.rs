//! fleet-shepherd's front. `--version`, `store` (the core the bash entry and its check and pass
//! libs call: the lease, the log, say and the acting samples) and the read verbs `stats`, `stuck`,
//! `passes` and `budget` are native; every other verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

use fleet::shepherd::stats;

fn main() {
    fleet::front::main_with(
        "fleet-shepherd",
        fleet::shepherd::cli::run,
        &[
            ("stats", stats::stats_verb),
            ("stuck", stats::stuck_verb),
            ("passes", stats::passes_verb),
            ("budget", stats::budget_verb),
        ],
    )
}
