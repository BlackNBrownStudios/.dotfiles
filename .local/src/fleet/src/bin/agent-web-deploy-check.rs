//! agent-web-deploy-check: dotfiles-autopull's check after it restarts agent-web, a cold and a warm
//! pass of every tab. There is no bash tool behind it, so `--version` says `bash none`. Its code:
//! [`fleet::web_check::deploy`].

fn main() {
    fleet::front::main_native("agent-web-deploy-check", fleet::web_check::deploy::run)
}
