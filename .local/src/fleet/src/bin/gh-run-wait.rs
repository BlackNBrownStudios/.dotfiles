//! gh-run-wait: wait for one Actions run to finish, all Rust ([`fleet::gh_run_wait`]). There is no
//! bash tool behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("gh-run-wait", fleet::gh_run_wait::main)
}
