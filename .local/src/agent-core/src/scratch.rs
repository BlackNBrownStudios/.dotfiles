//! The one test temp dir every crate's tests use: fleet-base `test_util` re-exports it for fleet's, and
//! agent-core, hub-core, hub-tui and notes-cli reach it here (fleet-base depends on agent-core, so the
//! type lives in the lower crate).

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A fresh scratch dir per call, removed on drop. A process-wide count makes each path its own, so a
/// helper that several parallel tests call with one `name` (bench::models `rt()`) never has its dir
/// removed by another test's drop while it reads (PR #6057's red).
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("fleet-test-{}-{n}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Scratch(p.canonicalize().unwrap())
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

#[cfg(test)]
mod tests {
    use super::Scratch;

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
