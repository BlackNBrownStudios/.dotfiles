//! notes-version-summary: the model-drafted summary block of a frozen version note. There is no
//! bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::version_notes::summary`].

fn main() {
    fleet::front::main_native("notes-version-summary", fleet::version_notes::summary::run)
}
