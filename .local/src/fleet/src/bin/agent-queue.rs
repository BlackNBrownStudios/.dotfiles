//! agent-queue's front. `--version` and `store` (the store core the bash wrappers call, no user
//! verb but `lock-miss`) are native; every other verb is the bash entry's, exec'd with the same
//! arguments, so the bash tool runs exactly as it did when the link pointed at it.

use fleet::front;
use std::os::unix::process::CommandExt;
use std::process::{exit, Command};

const TOOL: &str = "agent-queue";
/// The bash entry or this binary's checkout cannot be found (sysexits EX_CONFIG).
const EX_CONFIG: i32 = 78; // mechanism: the sysexits code, an exit contract
/// The checkout's bash is not the bash this binary was built against: rebuild it.
const EX_STALE: i32 = 3; // mechanism: the exit contract fleet-node ready and the CI check read

fn die(code: i32, msg: &str) -> ! {
    eprintln!("{TOOL}: {msg}");
    exit(code)
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // The store ops are what the bash calls, so they never check skew: a stale build fails its
    // `--version` (fleet-node ready, CI), not every queue read.
    if args.first().is_some_and(|a| a == "store") {
        let rest: Vec<String> = args[1..]
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        exit(fleet::queue::cli::run(&rest));
    }

    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .unwrap_or_else(|e| die(EX_CONFIG, &format!("cannot resolve its own path: {e}")));
    let dir = front::bash_dir(&exe, TOOL).unwrap_or_else(|e| die(EX_CONFIG, &e));

    if args.len() == 1 && args[0] == "--version" {
        println!("{}", front::version_line(TOOL));
        match front::skew(&dir) {
            Ok(None) => exit(0),
            Ok(Some(now)) => die(
                EX_STALE,
                &format!(
                    "built against bash {}, the checkout's is {now}: {}",
                    front::BASH_HASH,
                    front::rebuild_hint(&dir)
                ),
            ),
            Err(e) => die(EX_CONFIG, &e),
        }
    }

    let entry = dir.join(TOOL);
    let err = Command::new(&entry).args(&args).exec();
    die(126, &format!("exec {}: {err}", entry.display()))
}
