//! notes-roll: roll a project to its next version with the tag guard, the agent changelog and the
//! summary. There is no bash tool behind it, so `--version` says `bash none`. Its code:
//! [`fleet::version_notes::roll`].

fn main() {
    fleet::front::main_native("notes-roll", fleet::version_notes::roll::run)
}
