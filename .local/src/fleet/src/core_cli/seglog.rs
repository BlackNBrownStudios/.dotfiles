//! `agent-core seglog <verb> PATH`: a store log kept as segments ([`agent_core::seglog`]), for the
//! shell and Python writers and readers. PATH is the log's one-file path (`~/.agent/shepherd/watch.log`).
//!
//! - `append PATH`: stdin added to this machine's live segment, sealed first at the registry's cap.
//! - `read PATH`: every line of the log on stdout, every machine's.
//! - `adopt PATH`: the one-file log moved into a sealed segment; nothing to do when it is not there.
//!   Refused while a watch's probe still opens PATH itself. Why: the adopt of `shepherd/watch.log` left
//!   the coordinator-gone probe reading no file, and it tripped with no coordinator gone (ar-13452).
//!
//! Exit 1 and why on stderr when the log could not be written or read; 3 from `read` when there is no
//! such log yet, so a caller never takes a failed read for an empty log.

use super::usage;
use agent_core::seglog::{cap_bytes, Log};
use std::io::{Error, Read, Write};
use std::path::Path;
use yaml_rust2::YamlLoader;

/// `read`'s exit when the log is not there.
// mechanism: an exit code of the CLI's contract, no operator choice
const NO_LOG: i32 = 3;

/// Whether `cmd` names the file `name` anywhere but as the path given to `seglog read`. Only the file's
/// name is matched, since a probe may build its directory (`$d/watch.log`, `sessions/*/sessions.jsonl`),
/// and a path first put in a variable counts as opened: the variable's uses are not followed.
fn opens(cmd: &str, name: &str) -> bool {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    cmd.match_indices(name).any(|(at, _)| {
        let (before, after) = (&cmd[..at], &cmd[at + name.len()..]);
        if before.ends_with(in_name) || after.starts_with(in_name) {
            return false;
        }
        let word = before.rfind(char::is_whitespace).map_or(0, |i| i + 1);
        !before[..word].trim_end().ends_with("seglog read")
    })
}

/// The watches under `dir` whose probe opens `log` itself ([`opens`]), so moving the log blinds them. A
/// manifest that is no YAML is skipped: Sentinel shows it as an ERROR of its own.
fn blinded(log: &Path, dir: &Path) -> std::io::Result<Vec<String>> {
    let name = log.file_name().unwrap_or_default().to_string_lossy();
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r?,
    };
    let mut out = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "yaml") {
            continue;
        }
        let Ok(docs) = YamlLoader::load_from_str(&std::fs::read_to_string(&path)?) else {
            continue;
        };
        let probe = docs.first().and_then(|d| d["expect_cmd"].as_str());
        if probe.is_some_and(|c| opens(c, &name)) {
            out.push(path.display().to_string());
        }
    }
    out.sort();
    Ok(out)
}

/// `adopt`, once no watch under `watches` would be left reading a file that is gone.
fn adopt(path: &Path, log: &Log, host: &str, watches: &Path) -> std::io::Result<()> {
    if path.is_file() {
        let blind = blinded(path, watches)?;
        if !blind.is_empty() {
            return Err(Error::other(format!(
                "not moved, a watch's probe still opens it: {}. Have each read it as `agent-core seglog read <path>`, the path written out there, then run this again",
                blind.join(", ")
            )));
        }
    }
    log.adopt(host).map(|_| ())
}

fn act(verb: &str, path: &str) -> std::io::Result<()> {
    let log = Log::at(Path::new(path))?;
    let host = fleet_store::hosts::this_host;
    match verb {
        "append" => {
            let mut text = Vec::new();
            std::io::stdin().read_to_end(&mut text)?;
            log.append(&host(), text, cap_bytes())
        }
        "adopt" => {
            let watches = agent_core::store::path("watches");
            adopt(Path::new(path), &log, &host(), &watches)
        }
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

    #[test]
    fn a_probe_opens_a_log_unless_seglog_read_is_given_its_path() {
        for cmd in [
            r#"[ -r "$HOME/.agent/shepherd/watch.log" ]"#,
            r#"d="$HOME/.agent/shepherd"; tail "$d/watch.log""#,
            r#"cat ~/.agent/*/watch.log"#,
            r#"agent-core seglog read ~/a/other.log; cat ~/a/watch.log"#,
            r#"agent-core seglog read ~/a/watch.log; cat ~/a/watch.log"#,
        ] {
            assert!(opens(cmd, "watch.log"), "{cmd}");
        }
        for cmd in [
            r#""$core" seglog read "$HOME/.agent/shepherd/watch.log" | tail"#,
            "cat ~/a/notes-watch.log ~/a/watch.log.1 ~/a/watch.d/live-h.log",
            "agent-web-seat-check",
        ] {
            assert!(!opens(cmd, "watch.log"), "{cmd}");
        }
    }

    #[test]
    fn adopt_waits_for_a_watch_that_opens_the_log_itself() {
        let d = Scratch::new("core-seglog-watch");
        let (dir, watches) = (d.join("shepherd"), d.join("watches"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&watches).unwrap();
        let path = dir.join("watch.log");
        std::fs::write(&path, "old\n").unwrap();
        let log = Log::at(&path).unwrap();
        let watch = |cmd: &str| {
            let text =
                format!("name: w\nwhere: ~/.agent/shepherd/watch.log\nexpect_cmd: >-\n  {cmd}\n");
            std::fs::write(watches.join("w.yaml"), text).unwrap();
        };

        watch(r#"log="$HOME/.agent/shepherd/watch.log"; [ -r "$log" ] || exit 2"#);
        let e = adopt(&path, &log, "razer", &watches)
            .unwrap_err()
            .to_string();
        assert!(e.contains("w.yaml"), "{e}");
        assert!(path.exists());

        // NEGATIVE CONTROL: a probe on the reader, and prose that names the log, hold nothing.
        watch(r#"agent-core seglog read "$HOME/.agent/shepherd/watch.log" | tail -n 1"#);
        adopt(&path, &log, "razer", &watches).unwrap();
        assert!(!path.exists());
        assert_eq!(log.read().unwrap(), "old\n");
    }
}
