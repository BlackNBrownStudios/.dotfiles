//! One answer kept in a file for every surface on this machine (agent-web, the hub TUI, `hub
//! <cmd> --json`), so a slow command runs at most once per window however many read it: Infra's
//! Providers and Sessions > Lanes. A file is written whole or not at all, and an answer that is not
//! whole (a source failed) is never kept, so a failure is asked again on the next read.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::session_actions::Runner;

/// An answer that can be kept: its file, how long it is good for, how to read it fresh, when it
/// was read, and whether every source answered.
pub trait Kept: Serialize + DeserializeOwned {
    /// Its file name in hub's cache dir.
    const FILE: &'static str;
    /// How long a kept answer is served, seconds.
    const KEEP_SECS: i64;
    /// The answer read now, its commands run by `runner`.
    fn fresh(runner: &dyn Runner, now: i64) -> Self;
    /// When it was read, unix seconds.
    fn at(&self) -> i64;
    /// Every source answered; only such an answer is kept or served from the file.
    fn whole(&self) -> bool;
}

/// Where this machine keeps `T`: hub's cache dir.
pub fn path<T: Kept>() -> PathBuf {
    crate::jobs::Paths::from_env().cache.join(T::FILE)
}

/// This machine's `T`: the kept answer, or one read now.
pub fn read<T: Kept>() -> T {
    read_with(
        &crate::session_actions::System,
        &path::<T>(),
        crate::jobs::now(),
    )
}

/// The answer kept at `path` while it is whole and younger than `T::KEEP_SECS`, else a fresh one,
/// kept there when it is whole.
pub fn read_with<T: Kept>(runner: &dyn Runner, path: &Path, now: i64) -> T {
    let kept = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<T>(&s).ok())
        .filter(|v| v.whole() && (0..T::KEEP_SECS).contains(&(now - v.at())));
    if let Some(v) = kept {
        return v;
    }
    let v = T::fresh(runner, now);
    if v.whole() {
        store(path, &v);
    }
    v
}

/// Write `v` whole or not at all: a reader never sees half a file, and two writers in one process
/// (agent-web's refresh beside a request) each write their own temp file.
pub(crate) fn store<T: Serialize>(path: &Path, v: &T) {
    let (Ok(body), Some(dir)) = (serde_json::to_string(v), path.parent()) else {
        return;
    };
    if std::fs::create_dir_all(dir).is_ok() {
        // lossy: a cache; the next read asks the sources again (stderr is the TUI's screen).
        let _ = agent_core::files::replace(path, body);
    }
}
