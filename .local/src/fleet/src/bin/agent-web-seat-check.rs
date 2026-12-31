//! agent-web-seat-check: the agent-web-seat watch's probe, its tabs over the budget and its failed
//! web commands. There is no bash tool behind it, so `--version` says `bash none`. Its code:
//! [`fleet::web_check::seat`].

fn main() {
    fleet::front::main_native("agent-web-seat-check", fleet::web_check::seat::run)
}
