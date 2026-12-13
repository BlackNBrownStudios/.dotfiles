//! The read memo: one agent-queue read shared by every caller inside its TTL, the lists keyed on the store's mtimes too.

use super::*;

/// How many days back, today included, the memo's list reads finished items: the window a
/// `list_since` or `list(.., "all")` is picked from, and the one `agent-queue stats` covers.
pub const DONE_DAYS: i64 = 7;

/// How long a kept read stands while the store and the boards are unchanged, and how long the
/// stats stand at all (`Memo::stats`). `stats` carries ages and rates that move with the clock, a hold that lifts (a PR merged, a time reached)
/// changes no item file, and the board sheets a size is joined from are watched only in the two
/// roots below, so this bounds how stale any of those reads.
pub const MEMO_SECS: u64 = 60;

/// How long the window's earlier finished days stand while their directories are unchanged. They
/// carry no hold or age, so this bounds only the size and points joined from a board row, which
/// their key leaves out: a board sheet moves every few seconds, and with the past days a list
/// was 3870 items and 8.5 s at load 13, against 390 items and 6 s for today's (ar-7288). Once
/// it lapses with the days unchanged, the kept days answer while a read on its own thread
/// replaces them (`Memo::past`), so the bound is this plus that one read; a failed one drops
/// them. A list waited 6.7 s on that read for the clock alone (ar-7554).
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
        self.answer(ttl, false, key, read, |_| false)
    }

    /// `get`, save that when `held` a kept value under `ttl` old answers even when the store or
    /// the boards moved since its read (its key's day must still be today's): it is read again
    /// only once `ttl` lapses, however many writes come in between (`Memo::hold`).
    pub(super) fn get_held(
        &self,
        ttl: Duration,
        held: bool,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce(Option<&Key>) -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        self.answer(ttl, held, key, read, |_| false)
    }

    /// `get`, save that a kept value whose key is still `key()` and only `ttl` lapsed answers as
    /// it is when `lapsed`, handed that key, starts a read that will `replace` it. The kept value
    /// then stands another `ttl`, so one lapse starts one read.
    pub(super) fn get_or_lapsed(
        &self,
        ttl: Duration,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce(Option<&Key>) -> Result<T, String>,
        lapsed: impl FnOnce(&Key) -> bool,
    ) -> Result<Arc<T>, String> {
        self.answer(ttl, false, key, read, lapsed)
    }

    /// `get_or_lapsed` with `get_held`'s `held`.
    fn answer(
        &self,
        ttl: Duration,
        held: bool,
        key: impl FnOnce() -> Option<Key>,
        read: impl FnOnce(Option<&Key>) -> Result<T, String>,
        lapsed: impl FnOnce(&Key) -> bool,
    ) -> Result<Arc<T>, String> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let key = key();
        if let (Some(key), Some((k, at, v))) = (&key, &mut *kept) {
            let fresh = at.elapsed() < ttl;
            let same = k == key;
            if (fresh && (same || held && k.since == key.since)) || (same && lapsed(key)) {
                if !fresh {
                    *at = Instant::now();
                }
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

    /// How long the kept value still stands under `ttl` when `key()` is no longer its key, so a
    /// held read answers an older store: None when nothing is kept, it lapsed, or it is current.
    /// A read running now holds the lock: its key was made before the writes that may have
    /// woken the caller, so it counts as older and stands the whole `ttl`. Never waits.
    fn stale_for(&self, ttl: Duration, key: impl FnOnce() -> Option<Key>) -> Option<Duration> {
        let Ok(kept) = self.kept.try_lock() else {
            return Some(ttl);
        };
        let (k, at, _) = kept.as_ref()?;
        let left = ttl.checked_sub(at.elapsed()).filter(|d| !d.is_zero())?;
        let key = key()?;
        (*k != key && k.since == key.since).then_some(left)
    }

    /// What a read started by `get_or_lapsed` under `key` found: kept when it is `Ok`, dropped
    /// when it failed, so the next caller reads it and shows that error. Either only while the
    /// kept value is still under `key`, so it never replaces a read a changed key made.
    pub(super) fn replace(&self, key: &Key, read: Result<T, String>) {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.as_ref().is_some_and(|(k, _, _)| k == key) {
            *kept = read
                .ok()
                .map(|v| (key.clone(), Instant::now(), Arc::new(v)));
        }
    }
}

/// The `all` list and the stats `agent-queue` printed: the list kept until the store or a board
/// sheet moves (`Key`) or `MEMO_SECS` pass (in a process that called `hold`, until they pass),
/// the stats until `MEMO_SECS` pass. Every view in the process reads these, so a change to the store costs one list run, not one per view per refresh. The list is two reads:
/// `today` (every active item and today's finished ones), which a queue change runs again, and
/// `past` (the window's earlier finished days), which only a change in one of those days does.
pub struct Memo {
    store: PathBuf,
    boards: Vec<PathBuf>,
    pub(super) ttl: Duration,
    /// Whether `today` answers its kept read for the whole TTL whatever is written (`hold`).
    held: AtomicBool,
    /// The next `today` read answers only a kept read that is still current (`forget`).
    forgot: AtomicBool,
    /// How long `past` stands before it is read again: `PAST_SECS`, or the TTL when longer.
    pub(super) past_ttl: Duration,
    /// The runner that reads `past` again on its own thread once only `past_ttl` lapsed: `System`
    /// for `Memo::system`, whatever runner the caller passed, since that is the only memo a real
    /// store has. None (a test's memo unless it sets one): the caller waits on that read.
    pub(super) background: Option<Arc<dyn Runner + Send + Sync>>,
    today: Slot<Vec<Item>>,
    past: Arc<Slot<Vec<Item>>>,
    stats: Slot<Stats>,
    /// The background read of `past` last started, which a test joins (`Memo::settle`).
    #[cfg(test)]
    refresh: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Memo {
    pub fn new(store: PathBuf, boards: Vec<PathBuf>, ttl: Duration) -> Self {
        Memo {
            store,
            boards,
            ttl,
            held: AtomicBool::new(false),
            forgot: AtomicBool::new(false),
            past_ttl: ttl.max(Duration::from_secs(PAST_SECS)),
            background: None,
            today: Slot::new(),
            past: Arc::new(Slot::new()),
            stats: Slot::new(),
            #[cfg(test)]
            refresh: Mutex::new(None),
        }
    }

    /// The process's memo, over the store agent-queue uses (`AGENT_QUEUE_DIR`, else
    /// `~/.agent/queue`) and the project boards of the notes vault.
    pub fn system() -> &'static Memo {
        static MEMO: OnceLock<Memo> = OnceLock::new();
        MEMO.get_or_init(|| {
            let home = PathBuf::from(crate::plans::home());
            let store = super::store_dir();
            let notes = home.join(".notes");
            let boards = ["lab/projects/current", "lab/bnb/projects/current"]
                .iter()
                .map(|r| notes.join(r))
                .collect();
            let mut memo = Memo::new(store, boards, Duration::from_secs(MEMO_SECS));
            memo.background = Some(Arc::new(crate::session_actions::System));
            memo
        })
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
            store: stamp(&self.store, true, &since, None)?,
            boards: self.boards()?,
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

    /// From now on `today` answers its kept read until the TTL lapses, even when the store or a
    /// board moved since, so this process lists the queue at most once per TTL however many
    /// writes come in. Only the interactive hub calls it (`tui`): it is woken by every queue
    /// write and redraws from what it read, and the fleet writes the store several times a
    /// minute; its 6 lists in 20 s cost 3 to 4 CPU-s each (ar-9437). Its own writes `forget`.
    /// agent-web keeps a read per write, since a page loaded after a POST must show it.
    pub fn hold(&self) {
        self.held.store(true, Ordering::Relaxed);
    }

    /// The next `today` read answers its kept read only when the store and boards are unchanged
    /// since it, as an unheld memo does: a held process calls it after a write of its own and
    /// on the human's refresh, so what they did shows at once. Never waits on a read.
    pub fn forget(&self) {
        self.forgot.store(true, Ordering::Relaxed);
    }

    /// While `hold` keeps a `today` read that the store or boards have moved past, how long it
    /// still answers: a read woken by a write waits that long to see it, then lists once. None
    /// when unheld, after `forget`, or when a read now would find the store's current items.
    pub fn stale_for(&self) -> Option<Duration> {
        if !self.held.load(Ordering::Relaxed) || self.forgot.load(Ordering::Relaxed) {
            return None;
        }
        self.today.stale_for(self.ttl, || self.today_key())
    }

    /// `agent-queue list --state all --since <today>`: every active item and today's finished ones.
    pub(super) fn today(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        let held = self.held.load(Ordering::Relaxed) && !self.forgot.swap(false, Ordering::Relaxed);
        self.today.get_held(
            self.ttl,
            held,
            || self.today_key(),
            |_| run_list(runner, &["--state", "all", "--since", &days_ago(0)]),
        )
    }

    /// The items that finished in the window before today: `agent-queue list --state done
    /// --since <DONE_DAYS - 1 days ago>` less today's, which `today` holds (agent-queue has no
    /// end day, so the run lists today's too and they are dropped here). A lapse alone, with
    /// those days unchanged, answers the kept ones and reads them again on the background runner
    /// (`refresh_past`).
    fn past(&self, runner: &dyn Runner) -> Result<Arc<Vec<Item>>, String> {
        self.past.get_or_lapsed(
            self.past_ttl,
            || past_key(&self.store),
            |key| read_past(runner, key),
            |was| self.refresh_past(was),
        )
    }

    /// Read `past` under `key`, the one just made, on the background runner's own thread into
    /// its slot, unless a changed key read it meanwhile (`Slot::replace`). A day that changes
    /// during the read is a miss next time, as in `Slot::get`. False when the memo has no
    /// background runner.
    fn refresh_past(&self, key: &Key) -> bool {
        let Some(runner) = self.background.clone() else {
            return false;
        };
        let (slot, key) = (Arc::clone(&self.past), key.clone());
        let _read = std::thread::spawn(move || slot.replace(&key, read_past(&*runner, Some(&key))));
        #[cfg(test)]
        {
            *self.refresh.lock().unwrap_or_else(|e| e.into_inner()) = Some(_read);
        }
        true
    }

    /// Wait for the background read of `past` last started, so a test reads what it kept.
    #[cfg(test)]
    pub(super) fn settle(&self) {
        let read = self
            .refresh
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(read) = read {
            read.join().expect("the past days' read panicked");
        }
    }

    /// `agent-queue stats --json`, kept for the TTL and the day: a store or board change does not
    /// read it again. It covers the week, so one moved item shifts it by one, and re-run on every
    /// queue change it cost 9.8 s each time (#4600, ar-7521).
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

/// The items under the store `root`: with `active`, every state directory agent-queue keeps but
/// `done`, and from `done` the days from `from` on, before `until` when given. The loose files
/// beside the states (its logs) are written on every pass and are not items. None when the store
/// cannot be read.
fn stamp(root: &Path, active: bool, from: &str, until: Option<&str>) -> Option<Stamp> {
    let mut store = Stamp::default();
    for e in std::fs::read_dir(root).ok()?.flatten() {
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

/// `past`'s key: the window's done directories before today, and no board (`PAST_SECS`).
fn past_key(root: &Path) -> Option<Key> {
    let since = days_ago(DONE_DAYS - 1);
    let today = days_ago(0);
    Some(Key {
        store: stamp(root, false, &since, Some(&today))?,
        boards: Stamp::default(),
        since,
    })
}

/// The finished items `Memo::past` keeps. Days that hold no item (`key`) run nothing.
fn read_past(runner: &dyn Runner, key: Option<&Key>) -> Result<Vec<Item>, String> {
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
}
