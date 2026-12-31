//! fleet-shepherd's front, all Rust: every verb is served in process (`shepherd::cli`), and
//! `--version` prints the crate's hash with `bash none`. Called by a hook's name (argv[0]
//! `post-checkout`: `.githooks/post-checkout` is a link to this binary), it runs that verb with
//! git's arguments.

/// The git hooks this binary answers by the name it was called by.
const HOOKS: &[&str] = &["post-checkout"];

fn main() {
    let mut argv = std::env::args_os();
    let called = argv
        .next()
        .map(std::path::PathBuf::from)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    if HOOKS.contains(&called.as_str()) {
        let args: Vec<String> = std::iter::once(called)
            .chain(argv.map(|a| a.to_string_lossy().into_owned()))
            .collect();
        std::process::exit(fleet::shepherd::cli::main(&args));
    }
    fleet::front::main_native("fleet-shepherd", fleet::shepherd::cli::main)
}
