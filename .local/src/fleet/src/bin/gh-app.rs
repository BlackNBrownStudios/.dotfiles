//! gh-app: the fleet GitHub App's installation tokens, all Rust ([`fleet::gh_app`]). There is no bash
//! tool behind it, so `--version` says `bash none`.

fn main() {
    fleet::front::main_native("gh-app", fleet::gh_app::main)
}
