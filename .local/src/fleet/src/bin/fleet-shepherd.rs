//! fleet-shepherd's front, all Rust: every verb is served in process (`shepherd::cli`), and
//! `--version` prints the crate's hash with `bash none`. Called by a hook's name (argv[0]
//! `post-checkout`), it runs that verb with git's arguments. Why: a branch cut before ar-13148 has
//! `.githooks/post-checkout` as a link to this binary, and `crate_borrow` gives its tree this build.

fn main() {
    let hook = std::env::args_os().next().map(std::path::PathBuf::from);
    if hook.as_deref().and_then(|p| p.file_name()) == Some("post-checkout".as_ref()) {
        let args = std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned());
        let args: Vec<String> = std::iter::once("post-checkout".into())
            .chain(args)
            .collect();
        std::process::exit(fleet::shepherd::cli::main(&args));
    }
    fleet::front::main_native("fleet-shepherd", fleet::shepherd::cli::main)
}
