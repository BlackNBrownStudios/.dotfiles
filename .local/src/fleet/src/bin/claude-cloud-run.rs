//! claude-cloud-run: run a queue item as a Claude cloud session and hold the pane until its PR exists. There is
//! no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::cloud_run`].

fn main() {
    fleet::front::main_native("claude-cloud-run", fleet::cloud_run::main)
}
