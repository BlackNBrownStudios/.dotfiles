//! agentctl-docs-cleanup: the nightly docs cleanup pass, run by agentctl's docs-cleanup.conf. There
//! is no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::docs_cleanup`].

fn main() {
    fleet::front::main_native("agentctl-docs-cleanup", fleet::docs_cleanup::run)
}
