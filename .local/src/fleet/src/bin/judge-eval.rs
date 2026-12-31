//! judge-eval: every verb is native (judge_eval::cli).

fn main() {
    fleet::front::main_native("judge-eval", fleet::judge_eval::cli::main)
}
