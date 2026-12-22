//! File writes the stores share, and the flock with a deadline they take.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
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

/// A name for a temp file beside `file`, to fill and rename over it: `.<name>.<pid>.<n>`, a new `n`
/// each call, so two threads replacing one file at once never share it.
pub fn temp_beside(file: &Path) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let mut name = std::ffi::OsString::from(".");
    name.push(file.file_name().unwrap_or_default());
    let n = N.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{}.{n}", std::process::id()));
    file.with_file_name(name)
}

/// `bytes` written whole to a temp file beside `file` (mode 0600), then renamed over it, so a
/// reader never sees half of it and only its owner reads it. The temp is removed on any failure.
pub fn replace_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = &temp_beside(file);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_temps_beside_one_file_are_two_files() {
        let f = Path::new("/a/b/_rbw_listing");
        let (one, two) = (temp_beside(f), temp_beside(f));
        assert_ne!(one, two);
        for t in [one, two] {
            assert_eq!(t.parent(), f.parent());
            let name = t.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("._rbw_listing."), "{name}");
        }
    }
}
