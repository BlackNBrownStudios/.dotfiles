//! judge-eval's front. `--version`, `store` (the reads the bash entry calls), `prompts`, `calls`,
//! `kpi` and the scoring (`*`, any call no verb names) are native; log, cells and promote are the
//! bash entry's, exec'd with the same arguments.

fn main() {
    fleet::front::main_with(
        "judge-eval",
        fleet::judge_eval::cli::run,
        &[
            ("prompts", fleet::judge_eval::cli::prompts),
            ("calls", fleet::judge_eval::cli::calls),
            ("kpi", fleet::judge_eval::cli::kpi),
            ("*", fleet::judge_eval::cli::score),
        ],
    )
}
