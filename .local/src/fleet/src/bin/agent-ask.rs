//! agent-ask: the human<->agent ask queue, all Rust ([`fleet::ask::cli`]). There is no bash tool
//! behind it, so `--version` says `bash none`.

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("{}", fleet::front::version_line("agent-ask"));
        std::process::exit(0);
    }
    std::process::exit(fleet::ask::cli::main(&args))
}
