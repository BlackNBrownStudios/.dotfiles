//! The queue's read verbs in the hub's own process: `list`, `stats` and `show <slug> --json`, run by
//! hub-core for agent-web and the hub TUI where each used to spawn `agent-queue` (P10). The verb is
//! the one the binary runs (lists.rs, stats.rs), so no second reader of the item files exists;
//! only where its lines and refusals go differs: kept on this thread (`fleet_base::stream`) and handed
//! back as the stdout and the stderr the spawned verb would have had, Err on a non-zero exit.

use fleet_base::stream::{self, Errs};

/// Whether `args` is a verb this runs: `list`, `stats` and `show <slug>` with `--json` (the text
/// forms print through other paths, and the text `show` prints the file, which a hub never asks for).
pub fn runs(args: &[String]) -> bool {
    let json = args.iter().any(|a| a == "--json");
    match args.first().map(String::as_str) {
        Some("list" | "stats" | "show") => json,
        _ => false,
    }
}

/// `agent-queue <args>` for a read verb, in this process: its stdout, or its stderr when it exits
/// non-zero. None for any other verb, which the caller spawns.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    if !runs(args) {
        return None;
    }
    // A test's stub is a program, so this call swaps nothing of the process's own.
    if fleet_base::kept::stub(super::TOOL.name).is_some() {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = super::TOOL.call(&words).run();
        return Some(match r.rc {
            0 => Ok(r.out),
            _ => Err(r.err.trim_end().to_string()),
        });
    }
    let verb: fn(&[String]) -> i32 = match args[0].as_str() {
        "list" => super::lists::list,
        "stats" => super::stats::stats,
        _ => super::lists::show,
    };
    let ran = stream::run(b"", Errs::Kept, || verb(&args[1..]));
    Some(if ran.rc == 0 {
        Ok(String::from_utf8_lossy(&ran.out).into_owned())
    } else if ran.err.is_empty() {
        Err(format!("agent-queue: exit {}", ran.rc))
    } else {
        Err(ran.err.trim_end().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_read_verbs_run_here() {
        assert!(runs(&args(&["list", "--json"])));
        assert!(!runs(&args(&["list", "--state", "done"])));
        assert!(!runs(&args(&["stats"])));
        assert!(runs(&args(&["stats", "--json"])));
        assert!(runs(&args(&["show", "ar-1", "--json"])));
        assert!(!runs(&args(&["show", "ar-1"])));
        assert!(!runs(&args(&["drop", "ar-1"])));
        assert!(!runs(&[]));
        assert!(run(&args(&["add", "--project", "x"])).is_none());
    }

    #[test]
    fn a_refusal_is_kept_and_says_why() {
        // An unknown option is refused before any store is read.
        let r = run(&args(&["list", "--json", "--bogus"])).expect("list runs here");
        assert_eq!(r, Err("agent-queue: unknown option: --bogus".to_string()));
    }

    #[test]
    fn a_kept_read_never_waits_for_stdout() {
        // `hub --once` held stdout while it waited for this read (ar-11140).
        let _held = std::io::stdout().lock();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let ran = stream::run(b"", Errs::Kept, || {
                super::super::reads::print(&args(&["x"]));
                0
            });
            let _ = tx.send(ran.out);
        });
        // Reached only when the read is stuck on the lock: it has no I/O to be slow on.
        let stuck = std::time::Duration::from_secs(10);
        assert_eq!(rx.recv_timeout(stuck), Ok(b"x\n".to_vec()));
    }
}
