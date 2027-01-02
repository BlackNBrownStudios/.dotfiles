//! `--watch`, the runner: a sweep now, then one after each burst of saves, and again on a backoff
//! after a failure. Writers (notes, nvim) replace a file by rename, so the directories are watched
//! (inotifywait), not the files. Before each sweep a watcher whose binary changed on disk execs
//! the new one, so a merged fix is live at the next sweep, not at the next restart. Returns 1 when
//! inotifywait ends, so systemd restarts the runner.

use super::{conf_number, field, now, Pass};
use fleet::mtime;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, SystemTime};

/// The saves that wake a sweep: a sheet, the outbox, and a runners hold, so its release starts
/// the sweep it held back.
const INCLUDE: &str = r"/(README\.md|outbox\.md|runners(\.[^/]*)?)$";
/// The first wait before a failed sweep runs again by itself, doubling each failure, and the most it grows to.
const RETRY_S: i64 = 900; // mechanism: the backoff base; INBOX_RETRY_S overrides it for tests
const RETRY_MAX_S: i64 = 7200; // limit(fact): a failed sweep still retries every two hours, so a fixed fault heals by itself

/// The next wait after a failed sweep: RETRY_S (or `INBOX_RETRY_S`) first, then doubled, capped.
fn backoff(wait: i64) -> i64 {
    let first = std::env::var("INBOX_RETRY_S")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(RETRY_S);
    if wait == 0 { first } else { wait * 2 }.min(RETRY_MAX_S)
}

/// Recv from `rx`, for `secs` at most when given: Ok(line), Err(true) on timeout, Err(false) when it ended.
fn next(rx: &Receiver<String>, secs: Option<i64>) -> Result<String, bool> {
    match secs {
        Some(s) => rx
            .recv_timeout(Duration::from_secs(s.max(1) as u64))
            .map_err(|e| e == RecvTimeoutError::Timeout),
        None => rx.recv().map_err(|_| false),
    }
}

impl Pass {
    /// The directories whose saves wake a sweep: the outbox's, each project's (its human sheet
    /// holds the inbox), and the holds directory, for a runners hold going away.
    fn watch_dirs(&self) -> Vec<PathBuf> {
        let mut d: Vec<PathBuf> = Vec::new();
        if let Some(h) = agent_core::paths::env_path("AGENT_HOLD_DIR")
            .or_else(|| agent_core::store::dir("holds").ok())
        {
            let _ = std::fs::create_dir_all(&h);
            d.push(h);
        }
        d.extend(self.outbox.parent().map(PathBuf::from));
        let board: serde_json::Value = self.notes_json(&["board", "--json"]).unwrap_or_default();
        d.extend(
            board["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| PathBuf::from(field(p, "dir"))),
        );
        d.retain(|p| p.is_dir());
        d.sort();
        d.dedup();
        d
    }

    /// inotifywait over `dirs`, its lines on a channel.
    fn watcher(&self, dirs: &[PathBuf]) -> std::io::Result<(Child, Receiver<String>)> {
        let mut c = fleet_base::spawn(
            Command::new("inotifywait")
                .args([
                    "-m",
                    "-q",
                    "-e",
                    "close_write,moved_to,delete",
                    "--format",
                    "%w%f",
                    "--include",
                    INCLUDE,
                ])
                .args(dirs)
                .stdin(Stdio::null())
                .stdout(Stdio::piped()),
        )?;
        let out = c
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("no stdout"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Ok((c, rx))
    }

    pub(super) fn watch(&mut self) -> i32 {
        let quiet = match conf_number("INBOX_SWEEP_QUIET", 3600) {
            Ok(q) => q,
            Err(e) => {
                self.say(&format!("{e:#}"));
                return 1;
            }
        };
        let started = mtime(&self.exe);
        let mut wait = 0;
        loop {
            let dirs = self.watch_dirs();
            let Ok((mut child, rx)) = self.watcher(&dirs) else {
                self.say("--watch needs inotifywait (inotify-tools)");
                return 1;
            };
            self.watch_sweep(&mut wait, &mut child, started);
            let mut moved = false;
            loop {
                let ev = match next(&rx, (wait > 0).then_some(wait)) {
                    Ok(ev) => ev,
                    // A failed sweep has no event that says it would now pass, so it runs again
                    // on the backoff when no save comes first.
                    Err(true) => {
                        self.watch_sweep(&mut wait, &mut child, started);
                        continue;
                    }
                    Err(false) => break,
                };
                // The debounce: each read returns on the next save, or times out once the saves stop.
                let mut board = ev.ends_with("/README.md");
                let ended = loop {
                    match next(&rx, Some(quiet)) {
                        Ok(ev) => board |= ev.ends_with("/README.md"),
                        Err(timeout) => break !timeout,
                    }
                };
                if board {
                    self.board_changed();
                }
                self.watch_sweep(&mut wait, &mut child, started);
                if ended {
                    break;
                }
                if self.watch_dirs() != dirs {
                    moved = true;
                    break;
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if !moved {
                self.say("inotifywait ended");
                return 1;
            }
            self.say("a project came or went; watching the new set");
        }
    }

    /// Touch the board flag once a burst of sheet saves settles, before the sweep, so
    /// fleet-promote.path starts `fleet-dispatch fill --wake` and a row that turned ready is
    /// queued in about a minute, not at the next timed pass.
    fn board_changed(&self) {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.board_flag);
        if f.and_then(|f| f.set_modified(SystemTime::now())).is_err() {
            self.say(&format!(
                "cannot touch {}, so promote waits for the next pass",
                self.board_flag.display()
            ));
        }
    }

    /// One sweep, then `wait`: 0 after a clean sweep (or the sooner of the runners hold's until and
    /// the vague ask's expiry, which no save announces), else the backoff. A sweep stopped at its
    /// budget takes the backoff too: the retry is what notices a raise or midnight.
    fn watch_sweep(&mut self, wait: &mut i64, child: &mut Child, started: Option<SystemTime>) {
        if mtime(&self.exe) != started {
            self.say(&format!(
                "{} changed since this watcher started; running the new code",
                self.exe.display()
            ));
            let _ = child.kill();
            let e = Command::new(&self.exe)
                .args(std::env::args_os().skip(1))
                .exec();
            self.say(&format!(
                "the new binary did not start ({e}); this one runs on"
            ));
        }
        let rc = self.sweep(true);
        if rc == 0 {
            *wait = [self.hold_wake, self.ask_wake]
                .into_iter()
                .flatten()
                .min()
                .map_or(0, |w| (w - now()).max(1));
            return;
        }
        *wait = backoff(*wait);
        let w = *wait;
        let off = rc == fleet_base::EX_TEMPFAIL && super::stop_word() == "off";
        self.say(&match (rc == fleet_base::EX_TEMPFAIL, off) {
            (_, true) => format!("the sweep stopped: runner.inbox-triage.ENABLED is not yes (agentctl enable inbox-triage); it runs again in {w}s unless a save comes first"),
            (true, _) => format!("the sweep stopped at its budget; it runs again in {w}s unless a save comes first"),
            _ => format!("the sweep failed; it runs again in {w}s unless a save comes first"),
        });
        let at = now() + w;
        let hm = fleet_base::clock::local_clock(at);
        self.agentctl_report(&[
            &format!("detail={}; retry {hm}", self.summary),
            &format!("next={at}"),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backoff_doubles_to_its_cap() {
        let first = backoff(0);
        assert_eq!(backoff(first), (first * 2).min(RETRY_MAX_S));
        assert_eq!(backoff(RETRY_MAX_S), RETRY_MAX_S);
    }

    #[test]
    fn the_include_pattern_takes_sheets_the_outbox_and_runners_holds() {
        let re = fleet_base::ere::Ere::new(INCLUDE);
        for p in [
            "/a/README.md",
            "/n/outbox.md",
            "/h/runners",
            "/h/runners.razer",
        ] {
            assert!(re.is_match(p), "{p}");
        }
        assert!(!re.is_match("/a/notes.md") && !re.is_match("/h/cpu"));
    }

    #[test]
    fn a_save_is_read_and_an_ended_watch_is_no_timeout() {
        for secs in [None, Some(60)] {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send("/n/README.md".to_string()).unwrap();
            drop(tx);
            assert_eq!(next(&rx, secs), Ok("/n/README.md".to_string()));
            assert_eq!(next(&rx, secs), Err(false), "{secs:?}");
        }
    }

    #[test]
    fn a_settled_burst_touches_the_board_flag() {
        let dir = std::env::temp_dir().join(format!("triage-flag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Pass {
            board_flag: dir.join("board.changed"),
            ..Default::default()
        };
        p.board_changed();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
        let f = std::fs::File::options()
            .append(true)
            .open(&p.board_flag)
            .unwrap();
        f.set_modified(old).unwrap();
        p.board_changed();
        let at = std::fs::metadata(&p.board_flag)
            .unwrap()
            .modified()
            .unwrap();
        assert!(at > old);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
