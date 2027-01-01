//! What a kick waits for beside its round's launches (queue.sh round_next): the first of them to end,
//! or a move of the wake file. Why not bash's `wait -n`: it scans for a child already ended and then
//! blocks, so one that ends in between is reaped unseen, and beside a watch that never ends without a
//! wake it waited for good (bash 5.2 and 5.3, ar-11333). A pidfd stays readable once its process has
//! ended, so none is missed.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! round-next --of SHELL --wake FILE --served MTIME PID...   block until a child of the shell SHELL has ended or FILE's mtime is not MTIME (as `stat -c %y` prints it, empty for no file), and print `wake` and each ended PID, one a line; nothing when SHELL itself ended (queue.sh round_next)
//!
//! The wait itself is pidfd and inotify, which only Linux has (roundnext/watch.rs). Elsewhere `next` answers
//! Unsupported, which every caller reads as a wake it cannot watch for, so the module builds on macOS too.

use super::op::{text_out, Ops};
use fleet_base::call::{need, say, Call};
use fleet_base::clock::local_iso;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[cfg(target_os = "linux")]
mod watch;
#[cfg(target_os = "linux")]
pub(super) use watch::next;

#[cfg(not(target_os = "linux"))]
pub(super) fn next(_: i32, _: &[i32], _: &Path, _: &str) -> std::io::Result<Vec<String>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

const FLAGS: &[&str] = &["--of", "--wake", "--served"];
pub(crate) const OPS: &Ops = &[("round-next", FLAGS, usize::MAX, op)];

fn op(c: &Call) -> Result<i32, String> {
    let shell = pid(need(c, "--of")?)?;
    let wake = Path::new(need(c, "--wake")?);
    let served = need(c, "--served")?;
    let pids = c
        .words
        .iter()
        .map(|w| pid(w))
        .collect::<Result<Vec<_>, _>>()?;
    if pids.is_empty() {
        return Err("round-next: no pid to wait on".into());
    }
    match next(shell, &pids, wake, served) {
        Ok(next) => Ok(text_out(&next.join("\n"))),
        Err(e) => {
            say("fleet-dispatch", &format!("round-next: cannot watch: {e}"));
            Ok(2)
        }
    }
}

fn pid(word: &str) -> Result<i32, String> {
    word.parse()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("round-next: no pid {word}"))
}

/// The file's mtime as `stat -c %y` prints it (dispatch-wake.sh dispatch_wake_mtime), empty for none.
pub(super) fn mtime(file: &Path) -> String {
    let Ok(m) = file.metadata() else {
        return String::new();
    };
    let at = local_iso(m.mtime());
    let (day, clock, zone) = (&at[..10], &at[11..19], &at[19..]);
    format!("{day} {clock}.{:09} {zone}", m.mtime_nsec())
}
