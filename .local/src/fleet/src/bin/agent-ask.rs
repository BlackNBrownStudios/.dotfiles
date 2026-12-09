//! agent-ask's front. `--version`, `store` (the core the bash libs call: the ask files, the
//! option naming, the field drop) and the read verbs `list`, `count`, `show`, `decision`,
//! `answer-names` and `resumable` are native; every other verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with("agent-ask", fleet::ask::cli::store, fleet::ask::cli::VERBS)
}
