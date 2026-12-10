//! claude-acct's front. The launch verbs (pick, run, scope, link, plans-store, token, token push,
//! token-prefix, setup-token, check tokens) are native (`fleet::acct::launch`), and so are
//! `--version` and `store` (the core the bash libs call: a process's account, gateway and the live
//! claudes, an account's email); every other verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Some(code) = fleet::acct::launch::main(&args) {
        std::process::exit(code)
    }
    fleet::front::main("claude-acct", fleet::acct::cli::run)
}
