//! Kept reads that outlive the process. agent-web restarts on each landing that rebuilds it
//! (`dotfiles-autopull`), and a restart emptied every cache, so the first reads waited seconds.
//! A cache that opts in (`keep_across_restarts`) writes its kept read to
//! `~/.cache/agent-web/kept/<name>.json` when a refresh lands (at most once per `EVERY`) and at a
//! graceful stop (`save_on_stop`), and loads it at start as a stale read: answered at once, and
//! refreshed behind by the first request. The file names the build that wrote it; a file that
//! does not parse as this build's type is deleted, and that cache starts cold.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use super::{EventCache, Inner, Kept, ReadCache};

/// At most one write per cache this often: a refresh can land every few seconds, and a snapshot
/// only has to be younger than the gap between restarts; a stop writes the newest one anyway.
// mechanism: bounds disk writes per cache, not an operator setting
const EVERY: Duration = Duration::from_secs(60);

/// A cache's write of a landed read: rate-limited by `EVERY`, the file written off the runtime.
pub(super) type Save<T, K> = Box<dyn Fn(&Kept<T, K>) + Send + Sync>;

/// Each opted-in cache's write of what it keeps, for the stop.
static ON_STOP: Mutex<Vec<Box<dyn Fn() + Send>>> = Mutex::new(Vec::new());

/// Write every opted-in cache's kept read, at a graceful stop. A cache whose lock is held (a
/// cold read in flight) is skipped: its last landing is on disk already.
pub fn save_on_stop() {
    let saves = ON_STOP.lock().unwrap_or_else(|e| e.into_inner());
    for save in saves.iter() {
        save();
    }
    eprintln!("agent-web: wrote {} kept reads", saves.len());
}

/// Where the kept reads live.
pub fn dir() -> PathBuf {
    agent_core::session::home().join(".cache/agent-web/kept")
}

/// This binary's build: its file's mtime, so each rebuild names its own files.
fn build() -> &'static str {
    static BUILD: OnceLock<String> = OnceLock::new();
    BUILD.get_or_init(|| {
        std::env::current_exe()
            .and_then(std::fs::metadata)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or_else(String::new, |d| d.as_secs().to_string())
    })
}

#[derive(Serialize)]
struct Out<'a, K, T> {
    build: &'a str,
    key: &'a K,
    value: &'a T,
}

/// The file as read back: `build` is only named when a file is dropped.
#[derive(Deserialize)]
struct In<K, T> {
    key: K,
    value: T,
}

fn encode<T: Serialize, K: Serialize>(k: &Kept<T, K>) -> Option<Vec<u8>> {
    let out = Out {
        build: build(),
        key: &k.key,
        value: &*k.value,
    };
    serde_json::to_vec(&out).ok()
}

/// Write through a temp file and a rename, so a stop mid-write never leaves half a file.
fn write(path: &Path, bytes: &[u8]) {
    let tmp = path.with_extension("json.tmp");
    let done = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))
        .and_then(|()| std::fs::write(&tmp, bytes))
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = done {
        eprintln!("agent-web: cannot keep {}: {e}", path.display());
    }
}

/// The read a file holds, or None. A file that does not parse as this build's type, or does not
/// write back the same, is deleted.
fn load<T, K>(path: &Path) -> Option<(K, T)>
where
    T: Serialize + DeserializeOwned,
    K: DeserializeOwned,
{
    let bytes = std::fs::read(path).ok()?;
    let was: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    match parse::<T, K>(&was) {
        Ok(f) => Some((f.key, f.value)),
        Err(e) => {
            let from = was["build"].as_str().unwrap_or_default();
            eprintln!(
                "agent-web: dropped {} (build {from}, this build {}): {e}",
                path.display(),
                build()
            );
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

/// The file as this build's type. One whose value writes back different is refused: the type
/// skips a field when read, so the loaded copy would show it blank.
fn parse<T: Serialize + DeserializeOwned, K: DeserializeOwned>(
    was: &Value,
) -> Result<In<K, T>, String> {
    let f = In::<K, T>::deserialize(was).map_err(|e| e.to_string())?;
    match serde_json::to_value(&f.value).ok().as_ref() == Some(&was["value"]) {
        true => Ok(f),
        false => Err("its value does not write back the same".to_string()),
    }
}

impl<T, const TTL_SECS: u64, K> ReadCache<T, TTL_SECS, K>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
    K: Serialize + DeserializeOwned + PartialEq + Send + Sync + 'static,
{
    /// Keep this cache's read across a restart, in `dir()`.
    pub fn keep_across_restarts(&self) {
        self.keep_in(&dir());
    }

    /// Load the read kept in `dir` as a stale one, and write it there as refreshes land and at
    /// the stop.
    pub(super) fn keep_in(&self, dir: &Path) {
        let inner = self.inner();
        let path = dir.join(format!("{}.json", self.name));
        if let Some((key, value)) = load::<T, K>(&path) {
            if let Ok(mut slot) = inner.kept.try_lock() {
                // Unsettled and an `as_of` no outdate count reaches: stale from the first read,
                // and refreshed at once whatever the cache's floor.
                slot.get_or_insert(Kept {
                    at: Instant::now(),
                    key,
                    value: Arc::new(value),
                    as_of: u64::MAX,
                    cleared: inner.cleared.load(std::sync::atomic::Ordering::SeqCst),
                    settled: false,
                });
            }
        }
        let last = Mutex::new(None::<Instant>);
        let p = path.clone();
        let _ = inner.save.set(Box::new(move |k: &Kept<T, K>| {
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|at| at.elapsed() < EVERY) {
                return;
            }
            *last = Some(Instant::now());
            if let Some(bytes) = encode(k) {
                let p = p.clone();
                tokio::task::spawn_blocking(move || write(&p, &bytes));
            }
        }));
        let weak = Arc::downgrade(&inner);
        let on_stop = move || {
            let Some(inner) = weak.upgrade() else { return };
            let Ok(slot) = inner.kept.try_lock() else {
                return;
            };
            if let Some(bytes) = slot.as_ref().and_then(encode) {
                write(&path, &bytes);
            }
        };
        ON_STOP
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Box::new(on_stop));
    }
}

impl<T, const TTL_SECS: u64, K> EventCache<T, TTL_SECS, K>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
    K: Serialize + DeserializeOwned + PartialEq + Send + Sync + 'static,
{
    /// As `ReadCache::keep_across_restarts`.
    pub fn keep_across_restarts(&self) {
        self.last.keep_across_restarts();
    }
}

impl<T, K> Inner<T, K> {
    /// A read landed in the slot: write it, if this cache is kept across restarts.
    pub(super) fn landed(&self, kept: &Option<Kept<T, K>>) {
        if let (Some(save), Some(k)) = (self.save.get(), kept) {
            save(k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("agent-web-kept-{name}-{}", std::process::id()))
    }

    /// A restart: the read a stopped server kept answers the first request at once, and that
    /// request starts one refresh behind it, which lands in the slot.
    #[tokio::test]
    async fn a_cache_loaded_from_its_snapshot_answers_at_once_and_refreshes_once() {
        let mut rx = super::super::tests::announced();
        let dir = scratch("load");
        let before = Kept {
            at: Instant::now(),
            key: "q".to_string(),
            value: Arc::new(7u32),
            as_of: 0,
            cleared: 0,
            settled: true,
        };
        write(&dir.join("kept-test.json"), &encode(&before).unwrap());
        let cache: ReadCache<u32, 60, String> = ReadCache::new("kept-test");
        cache.keep_in(&dir);
        let reads = Arc::new(AtomicU32::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let read = |n: u32| {
            let (reads, gate) = (reads.clone(), gate.clone());
            async move {
                reads.fetch_add(1, Ordering::SeqCst);
                gate.notified().await;
                Ok::<u32, String>(n)
            }
        };
        let first = cache.get("q".to_string(), read(8)).await.unwrap();
        assert_eq!(*first, 7, "the snapshot, at once");
        let again = cache.get("q".to_string(), read(9)).await.unwrap();
        assert_eq!(*again, 7, "still the snapshot while the refresh runs");
        // A permit, so the refresh reads 8 whether or not it is waiting yet.
        gate.notify_one();
        super::super::tests::landed(&mut rx, "kept-test").await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "one refresh, not one per request"
        );
        let landed = cache.get("q".to_string(), read(10)).await.unwrap();
        assert_eq!(*landed, 8, "the refresh the first request started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_snapshot_of_another_type_is_dropped() {
        let dir = scratch("bad");
        let bad = dir.join("kept-test-bad.json");
        write(&bad, br#"{"build":"old","key":"q","value":"not a number"}"#);
        let other: ReadCache<u32, 60, String> = ReadCache::new("kept-test-bad");
        other.keep_in(&dir);
        assert!(
            !bad.exists(),
            "a file another build's type wrote is dropped"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_snapshot_that_reads_back_different_is_dropped() {
        #[derive(Serialize, Deserialize, PartialEq, Default)]
        struct Lossy {
            #[serde(skip_deserializing)]
            shown: u32,
        }
        let dir = scratch("lossy");
        let path = dir.join("kept-test-lossy.json");
        write(&path, br#"{"build":"x","key":null,"value":{"shown":3}}"#);
        let lossy: ReadCache<Lossy, 60> = ReadCache::new("kept-test-lossy");
        lossy.keep_in(&dir);
        assert!(
            !path.exists(),
            "a type that drops a field when read back is not loaded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
