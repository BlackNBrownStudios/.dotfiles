//! agent-voice: a gungan take typed into a live Claude session's pane, or started as a new one.
//! There is no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::voice`].

fn main() {
    fleet::front::main_native("agent-voice", fleet::voice::run)
}
