//! What the crate's tests share: scratch folders and logging stubs.

use std::fs;
use std::path::{Path, PathBuf};

/// A fresh scratch dir per call, removed on drop. A process-wide count makes each path its own, so a
/// helper that several parallel tests call with one `name` (bench::models `rt()`) never has its dir
/// removed by another test's drop while it reads (PR #6057's red).
pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(name: &str) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("fleet-test-{}-{n}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Scratch(p.canonicalize().unwrap())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn write(p: &Path, body: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// A command at `<dir>/stub` that appends its words to `<dir>/stub.log`, prints `out` and exits
/// `rc`; its path, for a setting that names a command (`AGENT_ASK_QUEUE_CMD`).
pub fn logging_stub(dir: &Path, rc: i32, out: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let (cmd, log, body) = (dir.join("stub"), dir.join("stub.log"), dir.join("stub.out"));
    write(&body, out);
    let script = format!(
        "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>'{}'\ncat '{}'\nexit {rc}\n",
        log.display(),
        body.display()
    );
    write(&cmd, &script);
    fs::set_permissions(&cmd, fs::Permissions::from_mode(0o755)).unwrap();
    cmd.to_string_lossy().into_owned()
}

/// The words of the last call to [`logging_stub`] in `dir`.
pub fn stub_last_call(dir: &Path) -> String {
    let log = fs::read_to_string(dir.join("stub.log")).unwrap_or_default();
    log.lines().last().unwrap_or_default().to_string()
}
