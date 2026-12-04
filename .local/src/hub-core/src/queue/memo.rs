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

/// How long the window's earlier finished days stand while their directories are unchanged. They
/// carry no hold or age, so this bounds only the size and points joined from a board row, which
/// their key leaves out: a board sheet moves every few seconds, and with the past days a list
/// was 3870 items and 8.5 s at load 13, against 390 items and 6 s for today's (ar-7288).
// mechanism: a cache bound on how stale a finished item's joined size reads, no operator choice
pub const PAST_SECS: u64 = 600;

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

/// What a kept read is keyed by: the queue store's items it reads (`Memo::store`) and the board
/// sheets a size and points are joined from.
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

    /// The kept value when its key is `key()` now and it is under `ttl` old, else `read`'s, which
    /// is handed that key. The key is made after the lock is taken and before the read, so a
    /// store that changes during the read is a miss next time. No key (a store that cannot be
    /// read) and a failed read keep nothing, so the view shows agent-queue's own error, never an
    /// older list.
    pub(super) fn get(
        &self,
        ttl: Duration,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce(Option<&Key>) -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let key = key();
        if let (Some(key), Some((k, at, v))) = (&key, &*kept) {
            if k == key && at.elapsed() < ttl {
                return Ok(Arc::clone(v));
            }
        }
        *kept = None;
        let v = Arc::new(read(key.as_ref())?);
        if let Some(key) = key {
            *kept = Some((key, Instant::now(), Arc::clone(&v)));
        }
        Ok(v)
    }
}

/// The `all` list and the stats `agent-queue` printed: the list kept until the store or a board
/// sheet moves (`Key`) or `MEMO_SECS` pass, the stats until `MEMO_SECS` pass. Every view in the
/// process reads these, so a change to the store costs one list run, not one per view per refresh. The list is two reads:
/// `today` (every active item and today's finished ones), which a queue change runs again, and
/// `past` (the window's earlier finished days), which only a change in one of those days does.
pub struct Memo {
    store: PathBuf,
    boards: Vec<PathBuf>,
    ttl: Duration,
    today: Slot<Vec<Item>>,
    past: Slot<Vec<Item>>,
    stats: Slot<Stats>,
}

impl Memo {
    pub fn new(store: PathBuf, boards: Vec<PathBuf>, ttl: Duration) -> Self {
        Memo {
            store,
            boards,
            ttl,
            today: Slot::new(),
            past: Slot::new(),
            stats: Slot::new(),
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

    /// The store's items: with `active`, every state directory agent-queue keeps but `done`, and
    /// from `done` the days from `from` on, before `until` when given. The loose files beside
    /// the states (its logs) are written on every pass and are not items. None when the store
    /// cannot be read.
    fn store(&self, active: bool, from: &str, until: Option<&str>) -> Option<Stamp> {
        let mut store = Stamp::default();
        for e in std::fs::read_dir(&self.store).ok()?.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            if e.file_name() != "done" {
                if active {
                    store.walk(&path, 0).ok()?;
                }
                continue;
            }
            if active {
                store.note(&e.metadata().ok()?);
            }
            for d in std::fs::read_dir(&path).ok()?.flatten() {
                let name = d.file_name();
                let Some(day) = name.to_str() else { continue };
                if day >= from && until.is_none_or(|u| day < u) {
                    store.walk(&d.path(), 0).ok()?;
                }
            }
        }
        Some(store)
    }

    /// The board sheets: <root>/<project>/<lane>/<sheet>, and <lane>/versions/<sheet>.
    fn boards(&self) -> Option<Stamp> {
        let mut boards = Stamp::default();
        for root in &self.boards {
            boards.walk(root, 3).ok()?;
        }
        Some(boards)
    }

    /// `today`'s key: the active states, today's done directory and the boards.
    fn today_key(&self) -> Option<Key> {
        let since = days_ago(0);
        Some(Key {
            store: self.store(true, &since, None)?,
            boards: self.boards()?,
            since,
        })
    }

    /// `past`'s key: the window's done directories before today, and no board (`PAST_SECS`).
    fn past_key(&self) -> Option<Key> {
        let since = days_ago(DONE_DAYS - 1);
        let today = days_ago(0);
        Some(Key {
            store: self.store(false, &since, Some(&today))?,
            boards: Stamp::default(),
            since,
        })
    }

    /// Every active item and each finished in the window, which `list` and `list_since` pick
    /// from, as `agent-queue list --state all --since <DONE_DAYS - 1 days ago>` lists them save
    /// the order: `today`'s items in agent-queue's order, then the earlier days' finished ones in
    /// theirs. When both miss (a cold start), they run side by side on a runner that allows it.
    pub(super) fn items(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        let (today, past) = match runner.shared() {
            Some(r) => std::thread::scope(|s| {
                let past = s.spawn(|| self.past(r));
                let today = self.today(r);
                let past = past
                    .join()
                    .unwrap_or_else(|_| Err("agent-queue list: panicked".into()));
                (today, past)
            }),
            None => {
                let today = self.today(runner)?;
                (Ok(today), self.past(runner))
            }
        };
        let (today, past) = (today?, past?);
        if past.is_empty() {
            return Ok(today);
        }
        Ok(Arc::new(today.iter().chain(past.iter()).cloned().collect()))
    }

    /// `agent-queue list --state all --since <today>`: every active item and today's finished ones.
    fn today(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        self.today.get(
            self.ttl,
            || self.today_key(),
            |_| run_list(runner, &["--state", "all", "--since", &days_ago(0)]),
        )
    }

    /// The items that finished in the window before today: `agent-queue list --state done
    /// --since <DONE_DAYS - 1 days ago>` less today's, which `today` holds (agent-queue has no
    /// end day, so the run lists today's too and they are dropped here). Days that hold no item
    /// run nothing.
    fn past(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        let ttl = self.ttl.max(Duration::from_secs(PAST_SECS));
        self.past.get(
            ttl,
            || self.past_key(),
            |key| {
                if key.is_some_and(|k| k.store.files == 0) {
                    return Ok(vec![]);
                }
                let today = days_ago(0);
                let done = run_list(
                    runner,
                    &["--state", "done", "--since", &days_ago(DONE_DAYS - 1)],
                )?;
                Ok(done
                    .into_iter()
                    .filter(|i| done_day(i).is_some_and(|d| d < today.as_str()))
                    .collect())
            },
        )
    }

    /// `agent-queue stats --json`, kept for the TTL alone: no store or board change reads it again.
    /// Its counts and medians cover the week, so an item that moved shifts them by one, and the
    /// run read the whole week's items, 9.8 s on every queue change (#4600, ar-7521). The day
    /// is in the key, so a new day reads again.
    pub(super) fn stats(&self, runner: &dyn Runner) -> Result<Arc<Stats>, String> {
        let key = || {
            Some(Key {
                store: Stamp::default(),
                boards: Stamp::default(),
                since: days_ago(0),
            })
        };
        self.stats.get(self.ttl, key, |_| run_stats(runner))
    }
}
