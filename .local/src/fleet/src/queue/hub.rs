//! The queue's read verbs in the hub's own process: `list`, `stats` and `show <slug> --json`, run by
//! hub-core for agent-web and the hub TUI where each used to spawn `agent-queue` (P10). The verb is
//! the one the binary runs (lists.rs, stats.rs), so no second reader of the item files exists;
//! only where its lines and refusals go differs. On this thread they are kept (`said`, `out`) and
//! handed back as the stdout and the stderr the spawned verb would have had, Err on a non-zero exit.
//!
//! Kept per thread, as hub-core reads on many at once; a command-line tool, which runs one verb at a
//! time and needs what a verb's children print too, calls through crate::kept.

use std::cell::RefCell;
use std::path::Path;
use std::process::{Command, Stdio};

/// What one in-process verb printed and refused with, on the thread that runs it.
#[derive(Default)]
struct Kept {
    out: Vec<String>,
    said: Vec<String>,
}

thread_local! {
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// A refusal or warning line: kept for the hub's caller when one runs, else on stderr.
pub(super) fn said(line: String) {
    let kept = KEPT.with(|k| {
        k.borrow_mut()
            .as_mut()
            .map(|k| k.said.push(line.clone()))
            .is_some()
    });
    if !kept {
        eprintln!("{line}");
    }
}

/// A line of stdout: kept for the hub's caller when one runs, else printed.
pub(super) fn out(line: &str) -> bool {
    KEPT.with(|k| {
        k.borrow_mut()
            .as_mut()
            .map(|k| k.out.push(line.to_string()))
            .is_some()
    })
}

/// Whether `args` is a verb this runs: `list`, `stats` and `show <slug>` with `--json` (the text
/// forms print through other paths, and the text `show` prints the file, which a hub never asks for).
pub fn runs(args: &[String]) -> bool {
    let json = args.iter().any(|a| a == "--json");
    match args.first().map(String::as_str) {
        Some("list" | "stats" | "show") => json,
        _ => false,
    }
}

/// Ends the capture when the verb returns or unwinds, so a panic on a worker thread cannot leave
/// the next read on it refused as nested.
struct Capture;

impl Capture {
    /// None when a capture is already open on this thread (left as it is).
    fn open() -> Option<Capture> {
        KEPT.with(|k| {
            let mut k = k.borrow_mut();
            k.is_none().then(|| {
                *k = Some(Kept::default());
                Capture
            })
        })
    }

    fn close(self) -> Kept {
        KEPT.with(|k| k.borrow_mut().take()).unwrap_or_default()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        KEPT.with(|k| *k.borrow_mut() = None);
    }
}

/// The answer of the program a test put in the queue's place, the seam `Tool::call` answers through.
fn stubbed(program: &Path, args: &[String]) -> Result<String, String> {
    let mut c = Command::new(program);
    let o = crate::output(c.args(args).stdin(Stdio::null())).map_err(|e| e.to_string())?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    if o.status.success() {
        Ok(text(&o.stdout))
    } else {
        Err(text(&o.stderr).trim_end().to_string())
    }
}

/// `agent-queue <args>` for a read verb, in this process: its stdout, or its stderr when it exits
/// non-zero. None for any other verb, which the caller spawns.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    if !runs(args) {
        return None;
    }
    if let Some(stub) = crate::kept::stub(super::TOOL.name) {
        return Some(stubbed(&stub, args));
    }
    let verb: fn(&[String]) -> i32 = match args[0].as_str() {
        "list" => super::lists::list,
        "stats" => super::stats::stats,
        _ => super::lists::show,
    };
    let Some(capture) = Capture::open() else {
        return Some(Err("agent-queue: a read verb ran inside another".into()));
    };
    let rc = verb(&args[1..]);
    let kept = capture.close();
    Some(if rc == 0 {
        Ok(kept.out.iter().map(|l| format!("{l}\n")).collect())
    } else if kept.said.is_empty() {
        Err(format!("agent-queue: exit {rc}"))
    } else {
        Err(kept.said.join("\n"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> bool {
        KEPT.with(|k| k.borrow().is_some())
    }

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
        assert!(!active(), "the capture ends with the verb");
    }

    #[test]
    fn a_verb_that_panics_leaves_no_capture_behind() {
        let r = std::thread::spawn(|| {
            let _c = Capture::open().expect("first");
            assert!(Capture::open().is_none(), "no nesting");
            assert!(active());
            panic!("a verb died");
        })
        .join();
        assert!(r.is_err());
        // The panic ran on its own thread; on this one a nested open is also refused and cleaned up.
        let c = Capture::open().expect("free");
        assert!(active());
        drop(c);
        assert!(!active());
    }

    #[test]
    fn lines_outside_a_run_go_to_the_process() {
        assert!(!out("x"));
    }
}
