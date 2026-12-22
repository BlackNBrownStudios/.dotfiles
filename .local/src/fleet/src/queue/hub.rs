//! The queue's verbs in the process that calls them, so a tool built from this crate runs no `agent-queue`:
//! `list`, `stats` and `show <slug> --json` for hub-core (agent-web and the hub TUI, P10), those reads
//! plus `mine --sid` and `set` for the fleet tools (`list`, `item`, `mine_of`, `set`). The verb is the
//! one the binary runs (lists.rs, stats.rs, reads.rs, setlink.rs), so no second reader or writer of the
//! item files exists; only where its lines and refusals go differs. On this thread they are kept
//! (`said`, `out`) and handed back as the stdout and the stderr the spawned verb would have had, Err on
//! a non-zero exit, or dropped where the caller reads the exit alone.
//!
//! The glue programs the hold world runs (`agent-queue glue pr-state`) stay `bin/agent-queue`
//! (`Setting::entry`, not the caller's own exe), the one program that answers them.

use super::cli::EX_NO;
use crate::call::strs;
use crate::json::{self, Value};
use std::cell::RefCell;

/// What one in-process verb printed and refused with, on the thread that runs it.
#[derive(Default)]
struct Kept {
    out: Vec<String>,
    said: Vec<String>,
}

thread_local! {
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// Whether a verb of this thread runs in another tool's process (so its glue entry is `bin/agent-queue`).
pub(super) fn active() -> bool {
    KEPT.with(|k| k.borrow().is_some())
}

/// A refusal or warning line: kept for the in-process caller when one runs, else on stderr.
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

/// A line of stdout: kept for the in-process caller when one runs, else printed.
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

type Verb = fn(&[String]) -> i32;

/// `verb` on `args` with its lines kept: its stdout, else its stderr and its exit.
fn kept(verb: Verb, args: &[String]) -> Result<String, (i32, String)> {
    let Some(capture) = Capture::open() else {
        return Err((EX_NO, "agent-queue: a verb ran inside another".into()));
    };
    let rc = verb(args);
    let kept = capture.close();
    if rc == 0 {
        Ok(kept.out.iter().map(|l| format!("{l}\n")).collect())
    } else if kept.said.is_empty() {
        Err((rc, format!("agent-queue: exit {rc}")))
    } else {
        Err((rc, kept.said.join("\n")))
    }
}

/// `agent-queue <args>` for a read verb, in this process: its stdout, or its stderr when it exits
/// non-zero. None for any other verb, which the caller spawns.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    if !runs(args) {
        return None;
    }
    let verb: Verb = match args[0].as_str() {
        "list" => super::lists::list,
        "stats" => super::stats::stats,
        _ => super::lists::show,
    };
    Some(kept(verb, &args[1..]).map_err(|(_, why)| why))
}

/// `agent-queue list --json <flags>`: the items as JSON text, or the refusal.
pub fn list(flags: &[&str]) -> Result<String, String> {
    kept(super::lists::list, &strs(&[&["--json"], flags].concat())).map_err(|(_, why)| why)
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or cannot be read.
pub fn item(slug: &str) -> Option<Value> {
    json::parse(&kept(super::lists::show, &strs(&[slug, "--json"])).ok()?)
}

/// `agent-queue mine --sid <sid> --newest`: the slug of the newest live item session `sid` works, None
/// when it works none or the queue cannot be read.
pub fn mine_of(sid: &str) -> Option<String> {
    let slug = kept(super::reads::mine, &strs(&["--sid", sid, "--newest"])).ok()?;
    Some(slug.trim_end().to_string()).filter(|s| !s.is_empty())
}

/// `agent-queue set <slug> <key=value>...`: its exit, what it said dropped.
pub fn set(slug: &str, fields: &[&str]) -> i32 {
    kept(super::setlink::set, &strs(&[&[slug], fields].concat())).map_or_else(|(rc, _)| rc, |_| 0)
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
    fn a_fleet_tools_calls_keep_what_the_verb_says() {
        // Each refused by its words, before any store is read.
        let r = list(&["--bogus"]);
        assert_eq!(r, Err("agent-queue: unknown option: --bogus".to_string()));
        assert_eq!(item(""), None);
        assert_eq!(mine_of(""), None);
        assert!(!active(), "the capture ends with the verb");
        // A call from inside a verb is refused, not run with its lines in the outer verb's.
        let c = Capture::open().expect("free");
        assert_eq!(set("ar-1", &["note=x"]), EX_NO);
        assert_eq!(mine_of("sid-1"), None);
        assert!(c.close().out.is_empty());
    }

    #[test]
    fn a_verb_hands_back_its_exit_with_its_words() {
        fn busy(_: &[String]) -> i32 {
            said("agent-queue: lock busy".into());
            75
        }
        fn quiet(_: &[String]) -> i32 {
            out("half a line");
            2
        }
        let busy = kept(busy, &[]);
        assert_eq!(busy, Err((75, "agent-queue: lock busy".to_string())));
        assert_eq!(kept(quiet, &[]), Err((2, "agent-queue: exit 2".into())));
    }

    #[test]
    fn lines_outside_a_run_go_to_the_process() {
        assert!(!out("x"));
    }
}
