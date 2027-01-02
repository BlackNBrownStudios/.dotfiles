//! The two temp-dir guards: `Scratch`, the test one every crate's tests use (fleet-base `test_util`
//! re-exports it for fleet's, and agent-core, hub-core, hub-tui and notes-cli reach it here: fleet-base
//! depends on agent-core, so the type lives in the lower crate), and `RunDir`, the runtime one every
//! tool that needs a private dir for the length of a run uses.

use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A fresh scratch dir per call, removed on drop. A process-wide count makes each path its own, so a
/// helper that several parallel tests call with one `name` (bench::models `rt()`) never has its dir
/// removed by another test's drop while it reads.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("fleet-test-{}-{n}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("the temp dir takes a new directory");
        Scratch(p.canonicalize().expect("the directory was just made"))
    }
}

impl Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A private dir for one run, removed on drop: mode 0700 and made with create-new semantics, so a path
/// another process planted is refused and never reused. `<prefix>.<pid>.<n>` under the base, the next
/// `n` when a name is taken.
pub struct RunDir(PathBuf);

impl RunDir {
    /// A new dir under `base` (made when missing).
    pub fn under(base: &Path, prefix: &str) -> io::Result<RunDir> {
        use std::os::unix::fs::DirBuilderExt;
        fs::create_dir_all(base)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", base.display())))?;
        // mechanism: names tried before a clash is a failure
        for n in 0..100 {
            let p = base.join(format!("{prefix}.{}.{n}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&p) {
                Ok(()) => return Ok(RunDir(p)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", p.display()))),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{}: no free {prefix}.{}.N name",
                base.display(),
                std::process::id()
            ),
        ))
    }

    /// A new dir under the system temp dir.
    pub fn new(prefix: &str) -> io::Result<RunDir> {
        RunDir::under(&std::env::temp_dir(), prefix)
    }
}

impl Deref for RunDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for RunDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::{RunDir, Scratch};

    #[test]
    fn a_run_dir_is_private_apart_per_call_and_goes_with_its_guard() {
        use std::os::unix::fs::PermissionsExt;
        let base = Scratch::new("rundir-base");
        let sub = base.join("not-yet");
        let a = RunDir::under(&sub, "t").unwrap();
        let b = RunDir::under(&sub, "t").unwrap();
        assert_ne!(a.to_path_buf(), b.to_path_buf());
        assert_eq!(
            std::fs::metadata(&*a).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let gone = a.to_path_buf();
        drop(a);
        assert!(!gone.exists() && b.is_dir());
    }

    #[test]
    fn a_taken_name_is_skipped_never_reused() {
        let base = Scratch::new("rundir-taken");
        let first = base.join(format!("t.{}.0", std::process::id()));
        std::fs::create_dir(&first).unwrap();
        std::fs::write(first.join("planted"), "x").unwrap();
        let d = RunDir::under(&base, "t").unwrap();
        assert_ne!(d.to_path_buf(), first);
        drop(d);
        assert!(first.join("planted").exists());
    }

    #[test]
    fn two_dirs_of_one_name_are_apart_and_each_goes_with_its_guard() {
        let a = Scratch::new("same");
        let b = Scratch::new("same");
        assert_ne!(a.0, b.0);
        assert!(a.is_dir() && b.is_dir());
        let gone = a.0.clone();
        drop(a);
        assert!(!gone.exists());
        assert!(b.is_dir(), "dropping one leaves the other");
    }
}
