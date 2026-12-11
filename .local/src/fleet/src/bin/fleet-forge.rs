//! fleet-forge: the CLI over agent-core's Forgejo client, the one copy of its rules. The bash libs
//! call it (`fleet_forge` in origin-repo.sh); there is no bash tool behind it, so `--version` says
//! `bash none`. Its verbs: [`fleet::forge`].

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("{}", fleet::front::version_line("fleet-forge"));
        std::process::exit(0);
    }
    std::process::exit(fleet::forge::run(&args))
}
