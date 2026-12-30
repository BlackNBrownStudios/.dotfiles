//! agentctl: manage the runners, the systemd units the confs in `~/.config/agentctl/agents/` describe.
//! There is no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::agentctl::cli`].

fn main() {
    fleet::front::main_native("agentctl", fleet::agentctl::cli::main)
}
