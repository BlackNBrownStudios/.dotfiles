//! Kept reads that outlive the process. agent-web restarts on each landing that rebuilds it
//! (`dotfiles-autopull`), and a restart emptied every cache, so the first reads waited seconds.
//! A cache `warm::kept` lists writes its kept read to
//! `~/.cache/agent-web/kept/<name>.json` when a refresh lands (at most once per `EVERY`) and at a
//! graceful stop (`save_on_stop`), and loads it at start. Written within `RESTART_GAP` of the
//! start (a restart, not an outage whose events went unseen), it loads at the age it had, fresh
//! for at most `LOADED_FOR`, so a restart reruns no CLI inside that window; any other is loaded
//! stale, answered at once and refreshed behind by the first request. A cache `never_older_than`
//! answers neither a stale load nor one past its age: the request waits on a read. The file names the build
//! that wrote it, when its read landed and when it was written; a file that does not parse as
//! this build's type, reads back different, or was written longer than `MAX_AGE` ago is deleted,
//! and that cache starts cold. A failed read is never written.

use agent_core::now_secs;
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

/// A snapshot written longer ago than this is not loaded: its sessions and counts are too old to
/// show even for the seconds before the first refresh lands (a host that was off overnight). It
/// counts from the write, not from when the read landed: until the stop, the server answered that
/// read at once to its next request, whatever its age.
// mechanism: bounds how long the server can have been gone, not an operator setting
const MAX_AGE: Duration = Duration::from_secs(30 * 60);

/// How soon after its write a kept read must load to count as fresh: a stop and start (a
/// landing's restart takes a few seconds), so no event that went unseen while the server was down
/// can be older than this. A longer gap (a crash, a lease moving hosts) loads it stale.
// mechanism: bounds the events a restart can miss, not an operator setting
const RESTART_GAP: Duration = Duration::from_secs(30);

/// The longest a loaded read answers with no refresh, whatever its TTL: the build before read it,
/// and a landing that changed its reader shows within this.
// mechanism: bounds how long the build before's read is served, not an operator setting
const LOADED_FOR: Duration = Duration::from_secs(120);

/// A cache's write of a landed read: rate-limited by `EVERY`, the file written off the runtime.
pub(super) type Save<T, K> = Box<dyn Fn(&Kept<T, K>) + Send + Sync>;

/// Each opted-in cache's write of what it keeps, for the stop.
static ON_STOP: Mutex<Vec<Box<dyn Fn() -> bool + Send>>> = Mutex::new(Vec::new());

/// Write every opted-in cache's kept read, at a graceful stop. A cache whose lock is held (a
/// cold read in flight) or whose read is unsettled is skipped: its last landing is on disk.
pub fn save_on_stop() {
    let saves = ON_STOP.lock().unwrap_or_else(|e| e.into_inner());
    let wrote = saves.iter().filter(|save| save()).count();
    eprintln!("agent-web: wrote {wrote} of {} kept reads", saves.len());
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
    /// Unix seconds when the read landed (`landed_at`), for its age at load.
    saved: u64,
    /// Unix seconds when the file was written, for `RESTART_GAP` and `MAX_AGE`.
    written: u64,
    key: &'a K,
    value: &'a T,
}

/// The file as read back: `build` is only named when a file is dropped.
#[derive(Deserialize)]
struct In<K, T> {
    #[serde(default)]
    saved: u64,
    #[serde(default)]
    written: u64,
    key: K,
    value: T,
}

fn encode<T: Serialize, K: Serialize>(k: &Kept<T, K>) -> Option<Vec<u8>> {
    encode_parts(&k.key, &*k.value, landed_at(k.at))
}

/// Unix seconds when a read kept since `at` landed: the stop writes a read that may be a TTL old,
/// so the write's own time would make it look fresh at the next start.
fn landed_at(at: Instant) -> u64 {
    now_secs().saturating_sub(at.elapsed().as_secs())
}

fn encode_parts<T: Serialize, K: Serialize>(key: &K, value: &T, saved: u64) -> Option<Vec<u8>> {
    let out = Out {
        build: build(),
        saved,
        written: now_secs(),
        key,
        value,
    };
    serde_json::to_vec(&out).ok()
}

/// Owner-only, through its own temp file and a rename (`auth::write_private`): a snapshot holds
/// every session's task, and a stop mid-write never leaves half a file.
fn write(path: &Path, bytes: &[u8]) -> bool {
    let done = crate::auth::write_private(path, bytes);
    if let Err(e) = &done {
        eprintln!("agent-web: cannot keep {}: {e:#}", path.display());
    }
    done.is_ok()
}

/// The file, or None. A file that does not parse as this build's type, or does not write back the
/// same, is deleted.
fn load<T, K>(path: &Path) -> Option<In<K, T>>
where
    T: Serialize + DeserializeOwned,
    K: DeserializeOwned,
{
    let bytes = std::fs::read(path).ok()?;
    let was: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    match parse::<T, K>(&was) {
        Ok(f) => Some(f),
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
    // Not `saved`: a read no page asked since it landed (judge-eval, the briefing) would be
    // dropped by a stop of any length, and rerun cold (ar-9428, ar-11317).
    let gone = now_secs().saturating_sub(f.written);
    if gone > MAX_AGE.as_secs() {
        return Err(format!("written {gone}s ago, past {}s", MAX_AGE.as_secs()));
    }
    match serde_json::to_value(&f.value).ok().as_ref() == Some(&was["value"]) {
        true => Ok(f),
        false => Err("its value does not write back the same".to_string()),
    }
}

/// A file written within `RESTART_GAP` of now: a stop and start, so the server ran until it wrote
/// it. False for one stamped ahead of this clock (a clock set back since).
fn restarted(written: u64) -> bool {
    now_secs()
        .checked_sub(written)
        .is_some_and(|gap| gap <= RESTART_GAP.as_secs())
}

/// When a loaded read counts as read, or None to load it stale: not a restart's (`restarted`), or
/// its read stamped ahead of this clock. Never older than its own age, and never fresh for longer
/// than `LOADED_FOR`.
fn loaded_at<K, T>(f: &In<K, T>, ttl: Duration) -> Option<Instant> {
    if !restarted(f.written) {
        return None;
    }
    let age = Duration::from_secs(now_secs().checked_sub(f.saved)?);
    Instant::now().checked_sub(age.max(ttl.saturating_sub(LOADED_FOR)))
}

/// A cache whose read outlives the process: what `warm::kept` lists. Its value type writes and
/// reads back the same, which hub-core's `assert_reads_back` tests per type.
pub trait Keep: Sync {
    /// Its file's name in `dir()`, the cache's own; the warm test reads the list by it.
    #[cfg(test)]
    fn name(&self) -> &'static str;
    /// Load the read kept in `dir` at the age it had, and write it there as refreshes land and
    /// at the stop.
    fn keep_in(&self, dir: &Path);
}

impl<T, const TTL_SECS: u64, K> Keep for ReadCache<T, TTL_SECS, K>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
    K: Serialize + DeserializeOwned + PartialEq + Send + Sync + 'static,
{
    #[cfg(test)]
    fn name(&self) -> &'static str {
        self.name
    }

    fn keep_in(&self, dir: &Path) {
        let inner = self.inner();
        let path = dir.join(format!("{}.json", self.name));
        if let Some(f) = load::<T, K>(&path) {
            if let Ok(mut slot) = inner.kept.try_lock() {
                // Unsettled when `loaded_at` says stale: refreshed at once by the first request,
                // whatever the cache's floor. Counts from 0, the start's: an event or a write
                // since the start outdates it.
                let at = loaded_at(&f, Duration::from_secs(TTL_SECS));
                slot.get_or_insert(Kept {
                    at: at.unwrap_or_else(Instant::now),
                    key: f.key,
                    value: Arc::new(f.value),
                    as_of: 0,
                    cleared: 0,
                    settled: at.is_some(),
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
            // A kept read can run to megabytes (Costs, Worklog), so the value is written to JSON
            // off the async workers too, not only the file; the key is small.
            let Ok(key) = serde_json::to_value(&k.key) else {
                return;
            };
            let (value, p, saved) = (Arc::clone(&k.value), p.clone(), landed_at(k.at));
            tokio::task::spawn_blocking(move || {
                if let Some(bytes) = encode_parts(&key, &*value, saved) {
                    write(&p, &bytes);
                }
            });
        }));
        let weak = Arc::downgrade(&inner);
        let on_stop = move || {
            let Some(inner) = weak.upgrade() else {
                return false;
            };
            let Ok(slot) = inner.kept.try_lock() else {
                return false;
            };
            let bytes = slot.as_ref().filter(|k| k.settled).and_then(encode);
            bytes.is_some_and(|b| write(&path, &b))
        };
        ON_STOP
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Box::new(on_stop));
    }
}

impl<T, const TTL_SECS: u64, K> Keep for EventCache<T, TTL_SECS, K>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
    K: Serialize + DeserializeOwned + PartialEq + Send + Sync + 'static,
{
    #[cfg(test)]
    fn name(&self) -> &'static str {
        self.last.name
    }

    fn keep_in(&self, dir: &Path) {
        self.last.keep_in(dir);
    }
}

impl<T, K> Inner<T, K> {
    /// A read landed in the slot: write it, if this cache is kept across restarts and `keep`
    /// settled it (a failed read is never what a restart starts from).
    pub(super) fn landed(&self, kept: &Option<Kept<T, K>>) {
        if let (Some(save), Some(k)) = (self.save.get(), kept.as_ref().filter(|k| k.settled)) {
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

    /// A restart right after the stop: the read the stopped server kept is inside its TTL, so it
    /// answers with no refresh behind it, and the restart reruns none of its CLIs (ar-9071).
    #[tokio::test]
    async fn a_snapshot_inside_its_ttl_answers_with_no_refresh() {
        let dir = scratch("fresh");
        let before = Kept {
            at: Instant::now(),
            key: "q".to_string(),
            value: Arc::new(7u32),
            as_of: 0,
            cleared: 0,
            settled: true,
        };
        write(&dir.join("kept-test-fresh.json"), &encode(&before).unwrap());
        let cache: ReadCache<u32, 60, String> = ReadCache::new("kept-test-fresh");
        cache.keep_in(&dir);
        let reads = Arc::new(AtomicU32::new(0));
        let counted = reads.clone();
        let read = async move {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok::<u32, String>(8)
        };
        let got = cache.get("q".to_string(), read).await.unwrap();
        assert_eq!(*got, 7, "the snapshot");
        assert!(
            !cache.inner().refreshing.load(Ordering::SeqCst),
            "no refresh started behind a read inside its TTL"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file holding 3 for `()`, whose read landed `saved` and was written `written` (Unix s).
    fn file(saved: u64, written: u64) -> String {
        format!(r#"{{"build":"x","saved":{saved},"written":{written},"key":null,"value":3}}"#)
    }

    /// Loads `body` as `name` and asks it once, as a page or as the warm (`kept_only`): whether that
    /// first request started a refresh. The test runtime runs one thread, so the refresh it
    /// spawned has not run by the check.
    async fn refreshes_on_load(
        name: &'static str,
        body: String,
        outdate: bool,
        warm: bool,
    ) -> bool {
        let dir = scratch(name);
        write(&dir.join(format!("{name}.json")), body.as_bytes());
        let c: ReadCache<u32, 60> = ReadCache::new(name);
        c.keep_in(&dir);
        if outdate {
            c.outdate();
        }
        let ask = c.get((), async { Ok::<u32, String>(4) });
        let got = match warm {
            true => super::super::kept_only(ask).await,
            false => ask.await,
        };
        assert_eq!(*got.unwrap(), 3, "{name}: the snapshot answers at once");
        let _ = std::fs::remove_dir_all(&dir);
        c.inner().refreshing.load(Ordering::SeqCst)
    }

    /// Fresh only after a restart: a file written past `RESTART_GAP` before the start (a crash,
    /// a lease moved) may have missed events, a read stamped ahead of the clock has no age to
    /// trust, and an event since the start outdates a fresh one.
    #[tokio::test]
    async fn a_snapshot_loads_fresh_only_right_after_a_stop() {
        let now = now_secs();
        let restart = file(now - 5, now - 1);
        assert!(!refreshes_on_load("kept-test-restart", restart, false, false).await);
        let outage = file(now - 5, now - RESTART_GAP.as_secs() - 5);
        assert!(refreshes_on_load("kept-test-outage", outage, false, false).await);
        let ahead = file(now + 600, now);
        assert!(refreshes_on_load("kept-test-ahead", ahead, false, false).await);
        let event = file(now - 5, now - 1);
        assert!(refreshes_on_load("kept-test-event", event, true, false).await);
    }

    /// The warm after a restart reruns no read the stop kept, however old: landings restart every
    /// 8 to 19 minutes, past every kept read's TTL, so it reran all of them (ar-9428). A page's
    /// request still refreshes one past its TTL, and the warm still refreshes one loaded stale.
    #[tokio::test]
    async fn the_warm_refreshes_no_read_a_restart_loaded() {
        let now = now_secs();
        // Landed 25 minutes before a stop 1 s ago: past its 60 s TTL.
        let old = || file(now - 25 * 60, now - 1);
        assert!(!refreshes_on_load("kept-test-warm-old", old(), false, true).await);
        assert!(!refreshes_on_load("kept-test-warm-event", old(), true, true).await);
        // Negative controls: a page's request, and a file an outage left (loaded stale).
        assert!(refreshes_on_load("kept-test-page-old", old(), false, false).await);
        let outage = file(now - 5, now - RESTART_GAP.as_secs() - 5);
        assert!(refreshes_on_load("kept-test-warm-outage", outage, false, true).await);
    }

    /// `MAX_AGE` counts how long the server was gone, not how old its read is. A lease lapse stops
    /// it for minutes, and each read landed over 30 minutes before was dropped and its tab read
    /// cold (ar-11317): it answers at once and refreshes behind, and a restart's stays fresh.
    #[tokio::test]
    async fn a_read_past_max_age_loads_unless_the_server_was_gone_that_long() {
        let now = now_secs();
        let landed = now - MAX_AGE.as_secs() - 600;
        let restart = file(landed, now - 1);
        assert!(!refreshes_on_load("kept-test-restart-old", restart, false, true).await);
        let lapse = file(landed, now - 209);
        assert!(refreshes_on_load("kept-test-lapse-old", lapse, false, true).await);
        // Negative control: a host off for longer than `MAX_AGE`.
        let dir = scratch("off-old");
        let off = dir.join("kept-test-off-old.json");
        write(&off, file(landed, now - MAX_AGE.as_secs() - 5).as_bytes());
        let c: ReadCache<u32, 60> = ReadCache::new("kept-test-off-old");
        c.keep_in(&dir);
        assert!(!off.exists(), "dropped");
        assert!(c.inner().kept.try_lock().unwrap().is_none(), "not loaded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A read with a long TTL loaded fresh answers no longer than `LOADED_FOR`: the build before
    /// read it.
    #[test]
    fn a_long_ttl_loads_fresh_for_at_most_loaded_for() {
        let dir = scratch("long");
        let now = now_secs();
        write(&dir.join("kept-test-long.json"), file(now, now).as_bytes());
        let c: ReadCache<u32, 3600> = ReadCache::new("kept-test-long");
        c.keep_in(&dir);
        let left = c.inner().kept.try_lock().unwrap().as_ref().map(|k| {
            assert!(k.settled);
            Duration::from_secs(3600).saturating_sub(k.at.elapsed())
        });
        assert!(left.expect("loaded") <= LOADED_FOR, "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The stop writes when the read landed, not when it wrote: a read a TTL old at the stop is
    /// as old at the next start.
    #[tokio::test(start_paused = true)]
    async fn the_snapshot_names_when_its_read_landed() {
        let kept = Kept {
            at: Instant::now(),
            key: (),
            value: Arc::new(7u32),
            as_of: 0,
            cleared: 0,
            settled: true,
        };
        tokio::time::advance(Duration::from_secs(90)).await;
        let file: Value = serde_json::from_slice(&encode(&kept).unwrap()).unwrap();
        let age = now_secs().saturating_sub(file["saved"].as_u64().unwrap());
        assert!(
            (90..=91).contains(&age),
            "saved {age}s before now, not at the write"
        );
    }

    /// A file written `secs` ago holding `value` under `key`.
    fn aged<T: Serialize, K: Serialize>(path: &Path, key: &K, value: &T, secs: u64) {
        write(path, &encode_parts(key, value, now_secs() - secs).unwrap());
    }

    /// A restart after a gap longer than the TTL: the kept read answers the first request at
    /// once, and that request starts one refresh behind it, which lands in the slot, floor or not.
    #[tokio::test]
    async fn a_snapshot_past_its_ttl_answers_at_once_and_refreshes_once() {
        let mut rx = super::super::tests::announced();
        let dir = scratch("load");
        aged(&dir.join("kept-test.json"), &"q".to_string(), &7u32, 120);
        // A floor as long as the TTL: the stale read is refreshed at once all the same.
        let cache: ReadCache<u32, 60, String> =
            ReadCache::new("kept-test").at_most_every(Duration::from_secs(60));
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

    /// `sample`, kept under `key` by a server stopped past the TTL, loads at start: the first
    /// request is answered with it while the read is still gated, and every request meanwhile
    /// shares the one refresh it started.
    async fn loads_and_refreshes_once<T, K>(name: &'static str, key: K, sample: T)
    where
        T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
        K: Serialize + DeserializeOwned + PartialEq + Clone + Send + Sync + 'static,
    {
        let mut rx = super::super::tests::announced();
        let dir = scratch(name);
        aged(&dir.join(format!("{name}.json")), &key, &sample, 120);
        let cache: ReadCache<T, 60, K> = ReadCache::new(name);
        cache.keep_in(&dir);
        let reads = Arc::new(AtomicU32::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let read = || {
            let (reads, gate, v) = (reads.clone(), gate.clone(), sample.clone());
            async move {
                reads.fetch_add(1, Ordering::SeqCst);
                gate.notified().await;
                Ok::<T, String>(v)
            }
        };
        let json = |v: &T| serde_json::to_value(v).unwrap();
        for _ in 0..2 {
            let got = cache.get(key.clone(), read()).await.unwrap();
            assert_eq!(json(&got), json(&sample), "{name}: the snapshot, at once");
        }
        gate.notify_one();
        super::super::tests::landed(&mut rx, name).await;
        assert_eq!(reads.load(Ordering::SeqCst), 1, "{name}: one refresh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The reads P6 of the load-times plan found slow after a restart, each through its own type.
    /// Their values are hub-core's to fill: its tests round-trip each one (`assert_reads_back`).
    #[tokio::test]
    async fn each_slow_read_loads_from_its_snapshot_and_refreshes_once() {
        use hub_core::{app_flags, builds, costs, epics, intake_review, jobs, queue};
        use hub_core::{settings_page, stages, tasks, worklog};
        loads_and_refreshes_once("kept-test-costs", (), costs::Costs::default()).await;
        loads_and_refreshes_once("kept-test-worklog", (), worklog::Gathered::default()).await;
        loads_and_refreshes_once("kept-test-settings", (), settings_page::Page::default()).await;
        loads_and_refreshes_once("kept-test-apps", (), app_flags::Page::default()).await;
        loads_and_refreshes_once("kept-test-epics", (), Vec::<epics::Chain>::new()).await;
        loads_and_refreshes_once("kept-test-stages", (), stages::Ladder::default()).await;
        loads_and_refreshes_once("kept-test-jobs", (), jobs::Jobs::default()).await;
        loads_and_refreshes_once("kept-test-builds", (), builds::Builds::default()).await;
        let board: Result<tasks::Feed, String> = Ok(tasks::Feed::default());
        loads_and_refreshes_once("kept-test-board", (), board).await;
        let stats: Result<Vec<hub_core::projects::Stats>, String> = Ok(Vec::new());
        loads_and_refreshes_once("kept-test-board-stats", (), stats).await;
        loads_and_refreshes_once("kept-test-inbox", (), intake_review::Review::default()).await;
        let at = Some((
            std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            7u64,
        ));
        loads_and_refreshes_once("kept-test-candidates", at, queue::Candidates::default()).await;
    }

    /// Home's parts, the one kept read whose type is agent-web's own (hub-core's are its tests,
    /// `assert_reads_back`), load from the file their own write leaves.
    #[test]
    fn home_parts_load_from_their_own_write() {
        let parts: crate::HomeParts = serde_json::from_value(serde_json::json!({
            "state": {"sessions": [{"target": "w:1", "phases_done": 1}]},
            "open": {"Ok": [{"id": "p-1", "stream": "dream", "project": "dotfiles",
                "title": "Fold the kept reads into one snapshot type, so a restart loads every hot cache at once (ar-8182)",
                "created": "2026-12-07T10:00:00Z"}]},
        }))
        .unwrap();
        let dir = scratch("home");
        let kept = Kept {
            at: Instant::now(),
            key: (),
            value: Arc::new(parts),
            as_of: 0,
            cleared: 0,
            settled: true,
        };
        write(&dir.join("kept-test-home.json"), &encode(&kept).unwrap());
        let home: ReadCache<crate::HomeParts, 60> = ReadCache::new("kept-test-home");
        home.keep_in(&dir);
        assert!(
            dir.join("kept-test-home.json").exists(),
            "loaded, not dropped as reading back different"
        );
        let loaded = home
            .inner()
            .kept
            .try_lock()
            .unwrap()
            .as_ref()
            .map(|k| k.value.clone());
        let loaded = serde_json::to_value(&*loaded.expect("loaded")).unwrap();
        assert_eq!(loaded, serde_json::to_value(&*kept.value).unwrap());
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
    fn a_snapshot_past_its_age_is_dropped() {
        let dir = scratch("old");
        let old = dir.join("kept-test-old.json");
        write(&old, br#"{"build":"x","saved":1,"key":null,"value":3}"#);
        let c: ReadCache<u32, 60> = ReadCache::new("kept-test-old");
        c.keep_in(&dir);
        assert!(!old.exists(), "a snapshot from 1970 is not loaded");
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
        let file = format!(
            r#"{{"build":"x","saved":{0},"written":{0},"key":null,"value":{{"shown":3}}}}"#,
            now_secs()
        );
        write(&path, file.as_bytes());
        let lossy: ReadCache<Lossy, 60> = ReadCache::new("kept-test-lossy");
        lossy.keep_in(&dir);
        assert!(
            !path.exists(),
            "a type that drops a field when read back is not loaded"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
