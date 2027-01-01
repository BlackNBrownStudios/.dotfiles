//! `agent-core seglog <verb> PATH`: a store log kept as segments ([`agent_core::seglog`]), for the
//! shell and Python writers and readers. PATH is the log's one-file path (`~/.agent/shepherd/watch.log`).
//!
//! - `append PATH`: stdin added to this machine's live segment, sealed first at the registry's cap.
//! - `read PATH`: every line of the log on stdout, every machine's.
//! - `adopt PATH`: the one-file log moved into a sealed segment; nothing to do when it is not there.
//!
//! Exit 1 and why on stderr when the log could not be written or read; 3 from `read` when there is no
//! such log yet, so a caller never takes a failed read for an empty log.

use super::usage;
use agent_core::seglog::{cap_bytes, Log};
use std::io::{Read, Write};
use std::path::Path;

/// `read`'s exit when the log is not there.
// mechanism: an exit code of the CLI's contract, no operator choice
const NO_LOG: i32 = 3;

fn act(verb: &str, path: &str) -> std::io::Result<()> {
    let log = Log::at(Path::new(path))?;
    let host = fleet_store::hosts::this_host;
    match verb {
        "append" => {
            let mut text = Vec::new();
            std::io::stdin().read_to_end(&mut text)?;
            log.append(&host(), text, cap_bytes())
        }
        "adopt" => log.adopt(&host()).map(|_| ()),
        _ => match std::io::stdout().write_all(log.read()?.as_bytes()) {
            // The reader has all it wants (`| head`).
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
            r => r,
        },
    }
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let [verb @ ("append" | "read" | "adopt"), path] = a[..] else {
        return usage("seglog: append PATH (text on stdin) | read PATH | adopt PATH");
    };
    match act(verb, path) {
        Ok(()) => 0,
        Err(e) if verb == "read" && e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("agent-core: seglog read {path}: no such log");
            NO_LOG
        }
        Err(e) => {
            eprintln!("agent-core: seglog {verb} {path}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    fn code(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        let bad: [&[&str]; 4] = [&[], &["read"], &["seal", "/x.log"], &["read", "a", "b"]];
        for bad in bad {
            assert_eq!(code(bad), fleet_base::EX_USAGE, "{bad:?}");
        }
    }

    #[test]
    fn adopt_moves_the_log_and_read_fails_on_one_that_is_not_there() {
        let d = Scratch::new("core-seglog");
        let log = d.join("watch.log");
        let path = log.to_str().unwrap();
        assert_eq!(code(&["read", path]), NO_LOG);
        // NEGATIVE CONTROL: a log that is there and cannot be read is a failure, not a missing one.
        let dir = d.join("dir.log");
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(code(&["read", dir.to_str().unwrap()]), 1);
        std::fs::write(&log, "old\n").unwrap();
        assert_eq!(code(&["adopt", path]), 0);
        assert!(!log.exists());
        assert_eq!(code(&["read", path]), 0);
    }
}
