//! What the one-shot CLIs (notes-cli, timebox) share: the append-only logger and the SIGPIPE
//! reset. Behind the `cli` feature, so the long-running views build without jiff and libc.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// Structured, append-only logging so failures are diagnosable instead of silent.
/// Every command writes `[ts] [LEVEL] cmd: msg` to the file it was built with.
/// WARN/ERROR are always echoed to stderr; INFO only with `--verbose`.
pub struct Logger {
    path: PathBuf,
    verbose: bool,
}

impl Logger {
    pub fn new(path: PathBuf, verbose: bool) -> Self {
        Logger { path, verbose }
    }

    fn emit(&self, level: &str, cmd: &str, msg: &str) {
        let ts = jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%z");
        let line = format!("[{ts}] [{level}] {cmd}: {msg}\n");
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            // lossy: one log line; a WARN or ERROR is on stderr too.
            let _ = f.write_all(line.as_bytes());
        }
        if self.verbose || level == "WARN" || level == "ERROR" {
            eprintln!("{level} {cmd}: {msg}");
        }
    }

    pub fn info(&self, cmd: &str, msg: &str) {
        self.emit("INFO", cmd, msg);
    }
    pub fn warn(&self, cmd: &str, msg: &str) {
        self.emit("WARN", cmd, msg);
    }
    pub fn error(&self, cmd: &str, msg: &str) {
        self.emit("ERROR", cmd, msg);
    }
}

/// Restore default SIGPIPE handling so piping into `head`/`less` exits quietly (like `cat`)
/// instead of panicking with "Broken pipe". Rust ignores SIGPIPE by default, which turns a
/// closed pipe into a panic.
#[cfg(unix)]
pub fn reset_sigpipe() {
    // SAFETY: signal(2) with SIG_DFL installs no handler code; it runs once at the top of main.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
pub fn reset_sigpipe() {}
