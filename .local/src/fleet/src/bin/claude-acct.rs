//! claude-acct's front, all Rust: the launch and park verbs (`fleet::acct::launch`) and the report
//! verbs (`fleet::acct::cli`) are served in process, and `--version` prints the crate's hash with
//! `bash none`.

fn main() {
    fleet::front::main_native("claude-acct", fleet::acct::cli::run)
}
