//! One answer kept in a file for every surface on this machine (agent-web, the hub TUI, `hub
//! <cmd> --json`), so a slow command runs at most once per window however many read it: Infra's
//! Providers and Sessions > Lanes. A file is written whole or not at all, and an answer that is not
//! whole (a source failed) is never kept, so a failure is asked again on the next read.

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::Serialize;

/// An answer that can be kept: when it was read, and whether every source answered.
pub trait Kept: Serialize + DeserializeOwned {
    /// When it was read, unix seconds.
    fn at(&self) -> i64;
    /// Every source answered; only such an answer is kept or served from the file.
    fn whole(&self) -> bool;
}

/// The answer kept at `path` while it is whole and younger than `keep_secs`, else `fresh()`, kept
/// there when it is whole.
pub fn read_or<T: Kept>(path: &Path, now: i64, keep_secs: i64, fresh: impl FnOnce() -> T) -> T {
    let kept = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<T>(&s).ok())
        .filter(|v| v.whole() && (0..keep_secs).contains(&(now - v.at())));
    if let Some(v) = kept {
        return v;
    }
    let v = fresh();
    if v.whole() {
        store(path, &v);
    }
    v
}

/// Write `v` whole or not at all: a reader never sees half a file, and two writers in one process
/// (agent-web's refresh beside a request) each write their own temp file.
fn store<T: Serialize>(path: &Path, v: &T) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (Ok(body), Some(dir), Some(name)) = (
        serde_json::to_string(v),
        path.parent(),
        path.file_name().and_then(|n| n.to_str()),
    ) else {
        return;
    };
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
    if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
