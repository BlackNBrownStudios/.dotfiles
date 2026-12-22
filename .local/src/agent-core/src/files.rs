//! File writes the stores share, and the flock with a deadline they take.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// `text` added to the end of `path`, which is created when it is not there.
pub fn append(path: &Path, text: &str) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(text.as_bytes())
}

/// `touch`: the file exists after it, created empty when missing, and its mtime is now.
pub fn touch(p: &Path) -> bool {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()))
        .is_ok()
}

/// `p` with `s` appended to its last component (`a/b` and `.lock` -> `a/b.lock`).
pub fn with_suffix(p: &Path, s: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(s);
    PathBuf::from(o)
}

/// `bytes` written whole to `tmp` (mode 0600), then renamed over `file`, so a reader never sees
/// half of it and only its owner reads it. `tmp` sits beside `file`; it is removed on any failure.
pub fn replace_private(tmp: &Path, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let r = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| fs::rename(tmp, file));
    if r.is_err() {
        let _ = fs::remove_file(tmp);
    }
    r
}

/// Replace the file's text through `<file>.tmp`, so a reader never sees half of it.
pub fn replace(p: &Path, body: &str) -> std::io::Result<()> {
    let tmp = with_suffix(p, ".tmp");
    let r = fs::write(&tmp, body).and_then(|()| fs::rename(&tmp, p));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Shared,
    Exclusive,
}

/// Flock `f` within `secs`. The flock blocks in a thread and this waits on its answer, so the
/// timeout is the channel's, with no polling. A wait that runs out leaves that thread blocked
/// until the process exits; the caller exits on Busy.
pub fn flock_within(f: File, mode: Mode, secs: u64) -> std::io::Result<Option<File>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = match mode {
            Mode::Shared => f.lock_shared(),
            Mode::Exclusive => f.lock(),
        };
        let _ = tx.send(r.map(|()| f));
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(r) => r.map(Some),
        Err(_) => Ok(None),
    }
}
