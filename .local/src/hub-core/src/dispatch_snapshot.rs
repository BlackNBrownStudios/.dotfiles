//! fleet-dispatch's snapshots (`candidates.jsonl`, `hosts.json`), read where they are current. Only
//! the fleet lease holder runs real dispatch passes, so only its copies are written; another machine
//! keeps whatever it wrote when it last held the lease. A reader on such a machine reads the
//! holder's copy over the one ssh path (`fleet-host-run`), never its own leftover.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::session_actions::{argv, Runner};

/// One snapshot's text, its write time and where it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// The file's bytes as text, parsed by its reader, never shown as they are.
    pub raw: String,
    /// The file's mtime.
    pub written: Option<SystemTime>,
    /// The file as the human finds it: `~/...` here, `<holder>:~/...` on the holder.
    pub source: String,
}

/// The snapshot at `local`, this machine's path to it (`boards::candidates_file`,
/// `boards::dispatch_hosts_file`), as the fleet lease holder has it: this file when this machine
/// holds the lease or knows no holder (as `bar::document` decides), else the holder's file at the
/// same place under its home.
pub fn read(run: &dyn Runner, local: &Path) -> Result<Body, String> {
    if !crate::holder::elsewhere(run) {
        return here(local);
    }
    match run.output(&argv(&["fleet-lease", "holder"])) {
        Ok((0, h)) if !h.trim().is_empty() => hop(run, h.trim(), local),
        _ => Err("another machine holds the fleet lease and fleet-lease holder names none".into()),
    }
}

/// The snapshot at `path` on this machine. Only a reader that runs on the lease holder alone
/// (agent-web: its unit's ExecCondition) calls it directly; every other one goes through `read`.
pub fn here(path: &Path) -> Result<Body, String> {
    let source = agent_core::paths::tilde(path);
    let raw = std::fs::read_to_string(path).map_err(|e| missing(&source, e.kind(), &e))?;
    let written = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Ok(Body {
        raw,
        written,
        source,
    })
}

/// `local`'s file on `holder`, one `fleet-host-run` call that prints its mtime and then its body.
fn hop(run: &dyn Runner, holder: &str, local: &Path) -> Result<Body, String> {
    use fleet_tools::holder_file::{answer, hop as file_hop, Answer};
    let h = file_hop(holder, local);
    let (code, out) = run
        .output(&h.argv)
        .map_err(|e| format!("{}: {e}", h.source))?;
    match answer(&h, code, &out) {
        Answer::Body(stamp, raw) => Ok(Body {
            raw,
            written: stamp.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
            source: h.source,
        }),
        Answer::Missing => Err(missing(
            &h.source,
            std::io::ErrorKind::NotFound,
            &"not there",
        )),
        Answer::Failed(e) => Err(e),
    }
}

/// The words for a snapshot that cannot be read: none yet, or why not.
fn missing(source: &str, kind: std::io::ErrorKind, e: &dyn std::fmt::Display) -> String {
    match kind {
        std::io::ErrorKind::NotFound => {
            format!("no snapshot yet at {source}, the next dispatch pass writes one")
        }
        _ => format!("{source}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// `fleet-lease held` exits `held`, `fleet-lease holder` prints `razer-laptop`, and the hop
    /// prints `hop`; every call is kept.
    struct Fleet {
        held: i32,
        hop: (i32, String),
        ran: RefCell<Vec<Vec<String>>>,
    }

    impl Runner for Fleet {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            Err(format!("not a read: {argv:?}"))
        }
        fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
            self.ran.borrow_mut().push(argv.to_vec());
            Ok(match (argv[0].as_str(), argv.get(1).map(String::as_str)) {
                ("fleet-lease", Some("held")) => (self.held, String::new()),
                ("fleet-lease", Some("holder")) => (0, "razer-laptop\n".into()),
                ("env", _) => self.hop.clone(),
                _ => return Err(format!("unexpected {argv:?}")),
            })
        }
    }

    fn fleet(held: i32, hop: &str) -> Fleet {
        Fleet {
            held,
            hop: (0, hop.to_string()),
            ran: RefCell::new(vec![]),
        }
    }

    /// A stale local copy of the snapshot `name`, in a directory of its own for the test `test`:
    /// tests run in parallel in one process.
    fn stale(test: &str, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("hub-dispatch-snap-{pid}-{test}-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join(name);
        std::fs::write(&f, "leftover from Dec 12\n").unwrap();
        (dir, f)
    }

    #[test]
    fn a_machine_another_holds_the_lease_for_reads_the_holders_file_never_its_own() {
        for name in ["candidates.jsonl", "hosts.json"] {
            let (dir, f) = stale("non-holder", name);
            let run = fleet(1, "1798656966\n{\"key\":\"ar-12454\"}\n");
            let b = read(&run, &f).unwrap();
            assert_eq!(
                b.raw, "{\"key\":\"ar-12454\"}\n",
                "{name}: the holder's body"
            );
            assert!(!b.raw.contains("leftover"), "{name}: never the local copy");
            assert_eq!(
                b.written,
                Some(UNIX_EPOCH + Duration::from_secs(1_798_656_966)),
                "{name}: stamped with the holder's mtime"
            );
            assert!(b.source.starts_with("razer-laptop:"), "{}", b.source);
            let ran = run.ran.borrow();
            let hop = ran.last().unwrap();
            assert_eq!(&hop[2..4], ["fleet-host-run", "razer-laptop"]);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_holder_or_a_machine_that_knows_no_holder_reads_its_own_file() {
        for held in [0, 2] {
            let (dir, f) = stale(&format!("held-{held}"), "candidates.jsonl");
            let run = fleet(held, "never");
            let b = read(&run, &f).unwrap();
            assert_eq!(b.raw, "leftover from Dec 12\n", "held {held}");
            assert!(b.written.is_some());
            assert_eq!(
                run.ran.borrow().len(),
                1,
                "only the lease check: {:?}",
                run.ran
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_holder_with_no_snapshot_or_a_failed_hop_is_an_error_not_the_local_copy() {
        let (dir, f) = stale("errors", "hosts.json");
        let mut run = fleet(1, "");
        run.hop = (2, String::new());
        let e = read(&run, &f).unwrap_err();
        assert!(e.contains("no snapshot yet at razer-laptop:"), "{e}");
        run.hop = (255, String::new());
        let e = read(&run, &f).unwrap_err();
        assert!(e.contains("exited 255"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_under_home_goes_to_the_holder_as_a_path_under_its_home() {
        let local = agent_core::session::home().join(".local/state/agentctl/dispatch/hosts.json");
        let run = fleet(1, "1\n[]");
        let b = read(&run, &local).unwrap();
        assert_eq!(
            b.source,
            "razer-laptop:~/.local/state/agentctl/dispatch/hosts.json"
        );
        let ran = run.ran.borrow();
        assert_eq!(
            ran.last().unwrap().last().unwrap(),
            ".local/state/agentctl/dispatch/hosts.json"
        );
    }
}
