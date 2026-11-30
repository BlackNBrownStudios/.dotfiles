//! The read memo: one agent-queue read shared by every caller inside its TTL, keyed on the store's mtimes.

use super::*;

/// How many days back, today included, the memo's list reads finished items: the window a
/// `list_since` or `list(.., "all")` is picked from, and the one `agent-queue stats` covers.
pub const DONE_DAYS: i64 = 7;

/// How long a kept read stands while the store and the boards are unchanged. `stats` carries
/// ages and rates that move with the clock, a hold that lifts (a PR merged, a time reached)
/// changes no item file, and the board sheets a size is joined from are watched only in the two
/// roots below, so this bounds how stale any of those reads.
pub const MEMO_SECS: u64 = 60;

/// The files under a path: how many, their total size, and the newest mtime of any file or
/// directory, so a rewrite inside one clock tick that changes the size is still seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Stamp {
    files: u64,
    bytes: u64,
    newest: Option<SystemTime>,
}

impl Stamp {
    pub(super) fn note(&mut self, m: &std::fs::Metadata) {
        if let Ok(t) = m.modified() {
            self.newest = self.newest.max(Some(t));
        }
    }

    /// Fold in `dir` and what is under it down to `depth` levels. A directory that is not there
    /// adds nothing; one that cannot be read is Err, so no key is made for it.
    pub(super) fn walk(&mut self, dir: &Path, depth: u32) -> Result<(), ()> {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(()),
        };
        if let Ok(m) = std::fs::metadata(dir) {
            self.note(&m);
        }
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth > 0 {
                    self.walk(&e.path(), depth - 1)?;
                }
            } else {
                self.files += 1;
                self.bytes += m.len();
                self.note(&m);
            }
        }
        Ok(())
    }
}

/// What a kept read is keyed by: the queue store's items (the states' files and the last
/// `DONE_DAYS` done days) and the board sheets a size and points are joined from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Key {
    store: Stamp,
    boards: Stamp,
    /// The oldest day the list reads, so a new day reads again.
    since: String,
}

/// One kept read, held under its lock while it runs, so two views asking at once run it once.
pub(super) struct Slot<T> {
    kept: Mutex<Option<(Key, Instant, Arc<T>)>>,
}

impl<T> Slot<T> {
    pub(super) fn new() -> Self {
        Slot {
            kept: Mutex::new(None),
        }
    }

    /// The kept value when its key is `key()` now and it is under `ttl` old, else `read`'s. The
    /// key is made after the lock is taken and before the read, so a store that changes during
    /// the read is a miss next time. No key (a store that cannot be read) and a failed read keep
    /// nothing, so the view shows agent-queue's own error, never an older list.
    pub(super) fn get(
        &self,
        ttl: Duration,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce() -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let key = key();
        if let (Some(key), Some((k, at, v))) = (&key, &*kept) {
            if k == key && at.elapsed() < ttl {
                return Ok(Arc::clone(v));
            }
        }
        *kept = None;
        let v = Arc::new(read()?);
        if let Some(key) = key {
            *kept = Some((key, Instant::now(), Arc::clone(&v)));
        }
        Ok(v)
    }
}

/// The `all` list and the stats `agent-queue` printed, kept until the store or a board sheet
/// moves (`Key`) or `MEMO_SECS` pass. Every view in the process reads these two, so a change to
/// the store costs one list and one stats run, not one per view per refresh.
pub struct Memo {
    store: PathBuf,
    boards: Vec<PathBuf>,
    ttl: Duration,
    items: Slot<Vec<Item>>,
    stats: Slot<Stats>,
    reds: Slot<crate::reds::Reds>,
}

impl Memo {
    pub fn new(store: PathBuf, boards: Vec<PathBuf>, ttl: Duration) -> Self {
        Memo {
            store,
            boards,
            ttl,
            items: Slot::new(),
            stats: Slot::new(),
            reds: Slot::new(),
        }
    }

    /// The process's memo, over the store agent-queue uses (`AGENT_QUEUE_DIR`, else
    /// `~/.agent/queue`) and the project boards of the notes vault.
    pub fn system() -> &'static Memo {
        static MEMO: OnceLock<Memo> = OnceLock::new();
        MEMO.get_or_init(|| {
            let home = PathBuf::from(crate::plans::home());
            let store = std::env::var_os("AGENT_QUEUE_DIR")
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join(".agent").join("queue"), PathBuf::from);
            let notes = home.join(".notes");
            let boards = ["lab/projects/current", "lab/bnb/projects/current"]
                .iter()
                .map(|r| notes.join(r))
                .collect();
            Memo::new(store, boards, Duration::from_secs(MEMO_SECS))
        })
    }

    /// None when the store cannot be read: the read then runs, and says why.
    pub(super) fn key(&self) -> Option<Key> {
        let since = days_ago(DONE_DAYS - 1);
        let mut store = Stamp::default();
        // Every state directory agent-queue keeps, and from `done` only the window's days; the
        // loose files beside them (its logs) are written on every pass and are not items.
        for e in std::fs::read_dir(&self.store).ok()?.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            if e.file_name() != "done" {
                store.walk(&path, 0).ok()?;
                continue;
            }
            store.note(&e.metadata().ok()?);
            for d in std::fs::read_dir(&path).ok()?.flatten() {
                if d.file_name().to_str().is_some_and(|n| n >= since.as_str()) {
                    store.walk(&d.path(), 0).ok()?;
                }
            }
        }
        let mut boards = Stamp::default();
        for root in &self.boards {
            // <root>/<project>/<lane>/<sheet>, and <lane>/versions/<sheet>
            boards.walk(root, 3).ok()?;
        }
        Some(Key {
            store,
            boards,
            since,
        })
    }

    /// `agent-queue list --state all --since <DONE_DAYS - 1 days ago>`: every active item and
    /// each finished in the window, which `list` and `list_since` pick from.
    pub(super) fn items(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        self.items.get(
            self.ttl,
            || self.key(),
            || {
                run_list(
                    runner,
                    &["--state", "all", "--since", &days_ago(DONE_DAYS - 1)],
                )
            },
        )
    }

    pub(super) fn stats(&self, runner: &dyn Runner) -> Result<Arc<Stats>, String> {
        self.stats
            .get(self.ttl, || self.key(), || run_stats(runner))
    }

    /// `fleet-bench reds`, read by `read`, under the store's key: its rows are the queue's red
    /// items joined to what is red now, and the second caller of a pass (Alerts and Schedules
    /// both read it) waits for the first's run instead of starting its own, about 11 CPU-seconds
    /// at load (ar-6913). `MEMO_SECS` bounds how long a red that clears without an item moving
    /// still reads red.
    pub fn reds(
        &self,
        read: impl FnOnce() -> Result<crate::reds::Reds, String>,
    ) -> Result<Arc<crate::reds::Reds>, String> {
        self.reds.get(self.ttl, || self.key(), read)
    }
}
