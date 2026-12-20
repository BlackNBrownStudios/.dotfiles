//! File writes the stores share.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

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
