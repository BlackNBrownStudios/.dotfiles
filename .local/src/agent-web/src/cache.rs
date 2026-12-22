//! The one read cache every tab's slow read goes through. A read that takes seconds
//! (agent-queue, fleet-bench, Prometheus, journald, unit properties) is kept and served from
//! memory, so no page waits on a CLI it has read before.
//!
//! A kept read goes stale when its TTL passes or an event outdates it. A stale read is still
//! answered at once, and one refresh starts behind it (stale-while-revalidate); when the refresh
//! lands, a `ready` event names the cache, and the open page reads again and gets the fresh
//! answer from memory. Only the first read of a key waits (and, in a cache `never_older_than`,
//! one that finds the kept read too old), and requests that arrive together wait on that one
//! read instead of starting one each. A write this server just made calls
//! `clear`, which outdates the kept read like an event: the next read is answered from it at
//! once and refreshes behind, so no reader waits on a write. The page shows its write when the
//! `ready` event brings the refreshed read, or from the write route's answer once it reads it.
//! An answer made from a kept read a write has outdated says so (`stamped`), so the page keeps
//! the write it settled on top of it until an answer from after the write lands.

use std::cell::Cell;
use std::fmt::Debug;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::broadcast::{self, error::TryRecvError};
use tokio::sync::{Mutex, Notify, Semaphore, SemaphorePermit};
use tokio::time::Instant;

mod kept;
pub use kept::{dir as kept_dir, save_on_stop, Keep};

/// A refresh that takes longer than this writes a journal line: the request no longer waits on
/// it, so reqlog cannot see it, and a source that slows down must still show.
pub const SLOW_REFRESH: Duration = crate::reqlog::SLOW;

/// How young a kept read of an [`EventCache`] stays fresh through an event, unless its module sets
/// its own (`at_most_every`). Events land in bursts (a queue write every 17 s on the lease holder,
/// several files per write), so a read with no floor ran once per burst for as long as a page
/// was open. A module whose read is slower sets about four times its median refresh, so a read
/// is busy at most a fifth of the time; this default covers the reads under a second or so.
// mechanism: bounds how often an event reruns a read, not an operator setting
pub const EVENT_FLOOR: Duration = Duration::from_secs(5);

/// How many refreshes behind a stale answer run at once, server-wide (`limit_refreshes`). Most
/// are a CLI that keeps about a core busy for seconds (`fleet-bench reds` 20 s, agent-queue 3 to
/// 4 s), and reads kept from the same moment go stale together, at start and after each burst,
/// so unbounded they ran a dozen at once and peaked at 5 to 14 cores (ar-8484). The rest wait
/// for a slot and keep answering their kept read meanwhile.
// mechanism: bounds how many costly reads run at once, not an operator setting
pub const REFRESH_SLOTS: usize = 2;

/// How long one refresh holds its slot. A slower one runs on without it, so a hung read holds
/// back no other cache's refresh for longer than this.
// mechanism: bounds a stuck read's hold on the others, not an operator setting
const SLOT_HOLD: Duration = Duration::from_secs(60);

/// The refresh slots, set once at start (`limit_refreshes`). Unset (the tests), a refresh takes
/// none, so one test's refresh never waits on another's.
static SLOTS: OnceLock<Semaphore> = OnceLock::new();

/// Run at most `slots` refreshes at once from here on (`REFRESH_SLOTS`).
pub fn limit_refreshes(slots: usize) {
    let _ = SLOTS.set(Semaphore::new(slots));
}

/// Waits for a slot of `slots`, or for a write (`clear`), which is read at once in no slot, as
/// `after_floor` does for the floor. Returns the slot it got and the clear count the refresh
/// reads at. With no slots it returns at once.
async fn slot<T, K>(
    inner: &Inner<T, K>,
    slots: Option<&'static Semaphore>,
    cleared: u64,
) -> (Option<SemaphorePermit<'static>>, u64) {
    let Some(slots) = slots else {
        return (None, cleared);
    };
    let woke = inner.wake.notified();
    tokio::pin!(woke);
    woke.as_mut().enable();
    if inner.cleared.load(Ordering::SeqCst) == cleared {
        tokio::select! {
            // Never closed, so a permit comes once one is free.
            permit = slots.acquire() => return (permit.ok(), cleared),
            _ = woke => {}
        }
    }
    (None, inner.cleared.load(Ordering::SeqCst))
}

/// Runs `read` holding `permit`, given back when it lands or after `SLOT_HOLD`, whichever comes
/// first.
async fn held<F: Future>(permit: Option<SemaphorePermit<'_>>, read: F) -> F::Output {
    if permit.is_none() {
        return read.await;
    }
    tokio::pin!(read);
    tokio::select! {
        r = &mut read => r,
        _ = tokio::time::sleep(SLOT_HOLD) => {
            drop(permit);
            read.await
        }
    }
}

/// The header on an answer made from a kept read that a write since has outdated (`stamped`).
pub const BEFORE_WRITE: &str = "x-before-write";

tokio::task_local! {
    /// Set inside `stamped` once a cache answers the request a kept read from before a write.
    static READ_BEFORE_WRITE: Cell<bool>;
}

/// Runs a request's handler, and says whether any cache answered it a kept read that a write
/// this server made since has outdated: the answer may not hold that write yet. Any write counts,
/// not only one to the asked key, so the page holds a settled write a little longer at worst. A
/// read in a task of its own counts only when its task says so (`within`); the reads inside a
/// cache's own refresh (a kept read built from other caches, a project page) never do.
pub async fn stamped<F: Future>(handler: F) -> (F::Output, bool) {
    READ_BEFORE_WRITE
        .scope(Cell::new(false), async {
            let out = handler.await;
            (out, READ_BEFORE_WRITE.with(Cell::get))
        })
        .await
}

/// The request in `stamped` was answered a read from before a write.
fn read_before_write() {
    let _ = READ_BEFORE_WRITE.try_with(|b| b.set(true));
}

tokio::task_local! {
    /// Set over a read answered from the kept reads alone (`kept_only`).
    static KEPT_ONLY: ();
}

/// Runs `read` answered from the kept reads alone: a settled kept read it asks is answered with
/// no refresh behind it, stale or not, and a page's own request refreshes it as at any other time.
/// An unsettled read (none kept, or a write since) is read as usual, and so is one past its
/// cache's `never_older_than`. Two callers ask every kept
/// read just after a restart, when each one loaded from the stop is past its TTL: the start's warm
/// (`warm::rest`), which reran all of them (ar-9428), and the deploy check (`KEPT_UA`), whose
/// passes over every tab reran them too (ar-9704). A read moved into a task of its own stays in it
/// only through `carried` (`within` does) or `off`; a refresh is outside it.
pub async fn kept_only<F: Future>(read: F) -> F::Output {
    KEPT_ONLY.scope((), read).await
}

/// `read` in `kept_only` when `kept`, else as it is.
pub async fn kept_only_if<F: Future>(kept: bool, read: F) -> F::Output {
    if kept {
        kept_only(read).await
    } else {
        read.await
    }
}

/// The caller runs in `kept_only`.
fn in_kept_only() -> bool {
    KEPT_ONLY.try_with(|_| ()).is_ok()
}

/// `read` in the caller's `kept_only`, when it is in one, for a read it moves into a task of its
/// own: a task-local does not cross `tokio::spawn` (`off` carries it across `spawn_blocking`).
pub fn carried<F: Future>(read: F) -> impl Future<Output = F::Output> {
    kept_only_if(in_kept_only(), read)
}

/// What a request's user agent carries to be answered `kept_only`: agent-web-shot `--kept`, which
/// the deploy check runs, puts it there (the script's user agent carries this token). The check's two
/// passes ask every tab just after a restart, and the refreshes they started held agent-web at
/// 160 CPU-s 90 s after a landing, against 17 after a restart with no check (ar-9704).
pub const KEPT_UA: &str = "agent-web-kept";

/// Whether a request asks to be answered `kept_only`: its user agent carries `KEPT_UA`.
pub fn asks_kept_only(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| ua.contains(KEPT_UA))
}

/// Where a landed refresh is announced: the pages' event channel, set once at start. Unset (the
/// tests), nothing is announced.
static READY: OnceLock<broadcast::Sender<String>> = OnceLock::new();

/// Announce landed refreshes on `events`, the channel the pages listen to.
pub fn announce_to(events: broadcast::Sender<String>) {
    let _ = READY.set(events);
}

/// Tell the open pages `name`'s read landed: a refresh behind a stale answer, or a cold read
/// whose request gave up (`within`). The page reads again and gets it from memory.
pub fn ready(name: &str) {
    if let Some(tx) = READY.get() {
        let _ = tx.send(serde_json::json!({ "kind": "ready", "of": name }).to_string());
    }
}

/// True when `msg` is the event `ready` sends for `name`'s landed refresh.
pub fn is_ready(msg: &str, name: &str) -> bool {
    serde_json::from_str::<Value>(msg).is_ok_and(|v| v["kind"] == "ready" && v["of"] == name)
}

struct Kept<T, K> {
    at: Instant,
    key: K,
    value: Arc<T>,
    /// The outdate count when the read started: an event since makes it stale.
    as_of: u64,
    /// The clear count when the read started: a write since makes it stale.
    cleared: u64,
    /// False for an answer `keep` refused (a failure, an empty read): shown, then read again.
    settled: bool,
}

/// What a background refresh needs after the request that started it has gone: the kept read
/// and the two flags no writer or reader waits on a lock for.
struct Inner<T, K> {
    kept: Mutex<Option<Kept<T, K>>>,
    /// Bumped by each `clear`, so a write never waits on a read holding the lock, and a read
    /// that started before the write stays stale after it.
    cleared: AtomicU64,
    /// One refresh at a time; a guard resets it, so a refresh that panics does not wedge it.
    refreshing: AtomicBool,
    /// Signalled by `clear`, so a refresh waiting out the floor reads a write at once.
    wake: Notify,
    /// Writes each landed read to disk, for a cache kept across restarts (`kept.rs`).
    save: OnceLock<kept::Save<T, K>>,
}

/// The last read, kept for `TTL_SECS` and for the key it was read for (`()` when a module has
/// one read). The TTL is a type parameter so a module's cache can be a static.
pub struct ReadCache<T, const TTL_SECS: u64, K = ()> {
    /// What its `ready` event and its `refresh slow` line call it: the read, never its type.
    name: &'static str,
    /// Bumped by `outdate`, outside the lock, so the watcher never waits on a read.
    outdated: AtomicU64,
    /// How young a kept read stays fresh through an event (`at_most_every`); zero by default.
    floor: Duration,
    /// How old a kept read may be and still answer (`never_older_than`); None answers any age.
    max_age: Option<Duration>,
    inner: OnceLock<Arc<Inner<T, K>>>,
}

impl<T, const TTL_SECS: u64, K> ReadCache<T, TTL_SECS, K> {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            outdated: AtomicU64::new(0),
            floor: Duration::ZERO,
            max_age: None,
            inner: OnceLock::new(),
        }
    }

    /// An event outdates a kept read only once it is `floor` old: a read that costs more than the
    /// events' pace runs at most once a `floor`. A request that sees an event inside it answers the
    /// kept read and schedules one refresh for when the floor ends, announced as `ready` like any
    /// other. A clear is read at once, floor or not (`after_floor`).
    pub const fn at_most_every(mut self, floor: Duration) -> Self {
        self.floor = floor;
        self
    }

    /// A kept read `max_age` old, or one loaded stale from disk, is not answered: the request
    /// waits on a fresh read, as on a cold cache, in `kept_only` too. For a read whose reader
    /// judges what it holds against the clock, so an old answer reads as a fault.
    pub const fn never_older_than(mut self, max_age: Duration) -> Self {
        self.max_age = Some(max_age);
        self
    }

    fn inner(&self) -> Arc<Inner<T, K>> {
        self.inner
            .get_or_init(|| {
                Arc::new(Inner {
                    kept: Mutex::new(None),
                    cleared: AtomicU64::new(0),
                    refreshing: AtomicBool::new(false),
                    wake: Notify::new(),
                    save: OnceLock::new(),
                })
            })
            .clone()
    }

    /// What its `ready` event calls it.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The kept read is stale: the next request answers it and refreshes it behind.
    pub fn outdate(&self) {
        self.outdated.fetch_add(1, Ordering::SeqCst);
    }

    /// A write this server made: the kept read is stale, answered at once and refreshed behind
    /// by the next request. It takes no lock: a read in flight lands stale and refreshes again.
    pub fn clear(&self) {
        let inner = self.inner();
        inner.cleared.fetch_add(1, Ordering::SeqCst);
        inner.wake.notify_waiters();
    }
}

impl<T, const TTL_SECS: u64, K> ReadCache<T, TTL_SECS, K>
where
    T: Send + Sync + 'static,
    K: PartialEq + Send + Sync + 'static,
{
    /// Whether the kept read `k` may answer a request for `key` (`never_older_than`).
    fn answers(&self, k: &Kept<T, K>, key: &K) -> bool {
        let young = |max| k.settled && k.at.elapsed() < max;
        k.key == *key && self.max_age.is_none_or(young)
    }

    /// The read kept for `key`: answered at once, refreshed behind when stale. With nothing kept
    /// for `key`, `read` is awaited and an Ok answer kept. An Err is handed back and not kept.
    pub async fn get<E: Debug + Send + 'static>(
        &self,
        key: K,
        read: impl Future<Output = Result<T, E>> + Send + 'static,
    ) -> Result<Arc<T>, E> {
        self.get_if(key, read, |_| true).await
    }

    /// As `get`, settling an Ok answer only when `keep` says so: a read that came back empty is
    /// still answered, and refreshed behind the next request as a stale one is.
    pub async fn get_if<E: Debug + Send + 'static>(
        &self,
        key: K,
        read: impl Future<Output = Result<T, E>> + Send + 'static,
        keep: impl FnOnce(&T) -> bool + Send + 'static,
    ) -> Result<Arc<T>, E> {
        let inner = self.inner();
        let mut kept = inner.kept.lock().await;
        let now_as_of = self.outdated.load(Ordering::SeqCst);
        let now_cleared = inner.cleared.load(Ordering::SeqCst);
        let ttl = Duration::from_secs(TTL_SECS);
        // A write since the kept read (`clear`) makes it stale too, so a reader never waits on one.
        if let Some(k) = kept.as_ref().filter(|k| self.answers(k, &key)) {
            let value = k.value.clone();
            let (age, no_event) = (k.at.elapsed(), k.as_of == now_as_of);
            // An event inside the floor is refreshed once the floor ends, so its `ready` still
            // follows and the open page shows it with no further event to prompt it.
            let wrote = k.cleared != now_cleared;
            if wrote {
                read_before_write();
            }
            let settled = k.settled && !wrote;
            let wait = if is_fresh(settled, no_event, age, ttl, self.floor) {
                (!no_event).then(|| self.floor.saturating_sub(age))
            } else {
                Some(Duration::ZERO)
            };
            let no_refresh = settled && in_kept_only();
            if let Some(wait) = wait.filter(|_| !no_refresh) {
                if !inner.refreshing.swap(true, Ordering::SeqCst) {
                    drop(kept);
                    let (i, name) = (inner.clone(), self.name);
                    tokio::spawn(async move {
                        let cleared = after_floor(&i, wait, now_cleared).await;
                        // A write this server made is what the page just did: read at once, in no slot.
                        let slots = SLOTS.get().filter(|_| !wrote && cleared == now_cleared);
                        let (permit, cleared) = slot(&i, slots, cleared).await;
                        // Started once it has its slot, so its slow-read timing starts there.
                        let refresh = refresh(i, name, key, now_as_of, cleared, read, keep);
                        held(permit, refresh).await;
                    });
                }
            }
            return Ok(value);
        }
        // Nothing kept that may answer: wait for a read, holding the lock so others share it.
        let at = Instant::now();
        let value = Arc::new(read.await?);
        let settled = keep(&value);
        *kept = Some(Kept {
            at,
            key,
            value: value.clone(),
            as_of: now_as_of,
            cleared: now_cleared,
            settled,
        });
        inner.landed(&kept);
        Ok(value)
    }
}

/// Whether a kept read answers without a refresh behind it: settled, inside its TTL, and either
/// no event since it was read or younger than the cache's floor.
fn is_fresh(settled: bool, no_event: bool, age: Duration, ttl: Duration, floor: Duration) -> bool {
    settled && age < ttl && (no_event || age < floor)
}

/// Waits out the floor, or until a write, which is refreshed at once. Returns the clear count
/// the refresh reads at.
async fn after_floor<T, K>(inner: &Inner<T, K>, wait: Duration, cleared: u64) -> u64 {
    if wait.is_zero() {
        return cleared;
    }
    let woke = inner.wake.notified();
    tokio::pin!(woke);
    woke.as_mut().enable();
    if inner.cleared.load(Ordering::SeqCst) == cleared {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = woke => {}
        }
    }
    inner.cleared.load(Ordering::SeqCst)
}

/// Resets `refreshing` however the refresh ends, a panic included.
struct Refreshing<T, K>(Arc<Inner<T, K>>);

impl<T, K> Drop for Refreshing<T, K> {
    fn drop(&mut self) {
        self.0.refreshing.store(false, Ordering::SeqCst);
    }
}

/// One refresh behind a stale answer: kept if the slot still holds the same key, then announced.
/// A write meanwhile leaves it stale (its `cleared` is the one it started at), so the page's
/// re-read on the announcement starts the refresh that shows the write.
async fn refresh<T, K: PartialEq, E: Debug>(
    inner: Arc<Inner<T, K>>,
    name: &'static str,
    key: K,
    as_of: u64,
    cleared: u64,
    read: impl Future<Output = Result<T, E>>,
    keep: impl FnOnce(&T) -> bool,
) {
    let guard = Refreshing(inner);
    let at = Instant::now();
    let r = read.await;
    let took = at.elapsed();
    if took > SLOW_REFRESH {
        eprintln!("agent-web: {name} refresh slow: {}ms", took.as_millis());
    }
    let v = match r {
        Ok(v) => v,
        // The stale answer stays, and the next request tries again, one refresh at a time.
        Err(e) => {
            eprintln!(
                "agent-web: {name} refresh failed after {}ms: {e:?}",
                took.as_millis()
            );
            return;
        }
    };
    let inner = &guard.0;
    let mut kept = inner.kept.lock().await;
    // A read kept since this one started (a waited read past `max_age`) is the newer one.
    if !kept.as_ref().is_some_and(|k| k.key == key && k.at <= at) {
        return;
    }
    // Timed from when it landed, so a read slower than its TTL is not stale on arrival.
    let settled = keep(&v);
    *kept = Some(Kept {
        at: Instant::now(),
        key,
        value: Arc::new(v),
        as_of,
        cleared,
        settled,
    });
    inner.landed(&kept);
    drop(kept);
    // An unsettled answer is read again on the next request; announcing it would have the page
    // ask again at once, and again, for as long as the source stays down.
    if settled {
        ready(name);
    }
}

/// A [`ReadCache`] that an event outdates: the page refreshes on the same events, so a read
/// goes stale when one of `kinds` arrives, and never lives past the TTL should the watcher be
/// down. An event inside the floor (`EVENT_FLOOR`, or the module's `at_most_every`) is read
/// once the floor ends; a write (`clear`) is read at once.
pub struct EventCache<T, const TTL_SECS: u64, K = ()> {
    events: std::sync::Mutex<broadcast::Receiver<String>>,
    kinds: &'static [&'static str],
    last: ReadCache<T, TTL_SECS, K>,
}

/// Whether anything queued says a ledger changed; a missed event might have, so a lag or a
/// `resync` (the file watcher started late) counts as a change to every ledger. A `ready` is a
/// cache landing, not a ledger change: no kind list names it, so no cache refreshes on another's
/// landing: a read built from several caches joins them per request, or keeps its result keyed on
/// their reads' identity (`Same`), so a source's refresh is a new key, never a stale copy.
fn written(events: &mut broadcast::Receiver<String>, kinds: &[&str]) -> bool {
    let mut any = false;
    loop {
        match events.try_recv() {
            Ok(m) => {
                let v: Value = serde_json::from_str(&m).unwrap_or_default();
                any |= v["kind"]
                    .as_str()
                    .is_some_and(|k| k == "resync" || kinds.contains(&k));
            }
            Err(TryRecvError::Lagged(_)) => any = true,
            Err(_) => return any,
        }
    }
}

impl<T, const TTL_SECS: u64, K> EventCache<T, TTL_SECS, K>
where
    T: Send + Sync + 'static,
    K: PartialEq + Send + Sync + 'static,
{
    pub fn new(
        events: broadcast::Receiver<String>,
        kinds: &'static [&'static str],
        name: &'static str,
    ) -> Self {
        Self {
            events: std::sync::Mutex::new(events),
            kinds,
            last: ReadCache::new(name).at_most_every(EVENT_FLOOR),
        }
    }

    /// The read for `key`. Events are drained first, so one that arrived since the last request
    /// outdates the kept read.
    pub async fn get(
        &self,
        key: K,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Arc<T>, String> {
        self.get_if(key, read, |_| true).await
    }

    /// As `get`, settling the answer only when `keep` says so.
    pub async fn get_if(
        &self,
        key: K,
        read: impl FnOnce() -> T + Send + 'static,
        keep: impl FnOnce(&T) -> bool + Send + 'static,
    ) -> Result<Arc<T>, String> {
        let outdated = {
            let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
            written(&mut events, self.kinds)
        };
        if outdated {
            self.last.outdate();
        }
        self.last.get_if(key, off(read), keep).await
    }

    /// A write this server made: stale before its event arrives (`ReadCache::clear`).
    pub fn clear(&self) {
        self.last.clear();
    }

    /// As [`ReadCache::at_most_every`], in place of `EVENT_FLOOR`.
    pub fn at_most_every(mut self, floor: Duration) -> Self {
        self.last = self.last.at_most_every(floor);
        self
    }

    /// As [`ReadCache::never_older_than`].
    pub fn never_older_than(mut self, max_age: Duration) -> Self {
        self.last = self.last.never_older_than(max_age);
        self
    }
}

/// A view drawn over kept reads (a table's body, the cards, Home), kept while each read under it
/// is the same one: its key names every read by identity (`Same`) beside the view's own query, so
/// a source's refresh is a new key, drawn once, and every request on the same reads answers the
/// kept draw. The TTL only bounds how long a key nobody asks for again holds the slot, and how old
/// a drawn age gets. Its name is no read a page re-reads on: a redraw of a kept key draws the same.
pub struct ViewCache<T, const TTL_SECS: u64, K>(ReadCache<T, TTL_SECS, K>);

/// A kept table view's TTL (builds, tests, alerts): the key, not the TTL, ends a kept view.
pub(crate) const KEPT_VIEW_SECS: u64 = 600; // mechanism: bounds an unasked key's slot

impl<T, const TTL_SECS: u64, K> ViewCache<T, TTL_SECS, K> {
    pub const fn new(name: &'static str) -> Self {
        Self(ReadCache::new(name))
    }
}

impl<T, const TTL_SECS: u64, K> ViewCache<T, TTL_SECS, K>
where
    T: Send + Sync + 'static,
    K: PartialEq + Send + Sync + 'static,
{
    /// The view kept for `key`, else `draw` off the async workers; a draw that panicked is its Err.
    pub async fn get(
        &self,
        key: K,
        draw: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Arc<T>, String> {
        self.0.get(key, off(draw)).await
    }

    /// As `get`, for a draw that awaits reads of its own, settled only when `keep` says so: an
    /// unsettled view (a read under it failed) is answered and drawn again behind the next request.
    pub async fn get_if(
        &self,
        key: K,
        draw: impl Future<Output = T> + Send + 'static,
        keep: impl FnOnce(&T) -> bool + Send + 'static,
    ) -> Result<Arc<T>, String> {
        self.0
            .get_if(key, async move { Ok(draw.await) }, keep)
            .await
    }
}

impl<const TTL_SECS: u64, K> ViewCache<String, TTL_SECS, K>
where
    K: PartialEq + Send + Sync + 'static,
{
    /// A table's JSON body, kept for `key`: a draw that panicked answers each of `lists` empty
    /// with the error (`failed`).
    pub async fn body(
        &self,
        key: K,
        lists: &[&str],
        draw: impl FnOnce() -> String + Send + 'static,
    ) -> String {
        let body = self.get(key, draw).await;
        body.map_or_else(|e| failed(lists, e), |s| (*s).clone())
    }
}

/// A kept read named by identity, the key of a view cached over it: equal while the source still
/// answers the same `Arc`, unequal once it refreshes. Weak, so the key never keeps an old read alive,
/// and its allocation is never reused while the key holds it.
pub struct Same<T>(std::sync::Weak<T>);

impl<T> Same<T> {
    pub fn of(read: &Arc<T>) -> Self {
        Same(Arc::downgrade(read))
    }

    /// A read that may have failed, by identity; a failure by its words, so a new error is a new key.
    pub fn of_read(read: &Result<Arc<T>, String>) -> Result<Self, String> {
        read.as_ref().map(Same::of).map_err(Clone::clone)
    }
}

impl<T> PartialEq for Same<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

/// The body a table answers when its read failed: each of `lists` empty and the error, which
/// the page still renders.
pub fn failed(lists: &[&str], e: String) -> String {
    let mut body: serde_json::Map<String, serde_json::Value> = lists
        .iter()
        .map(|l| (l.to_string(), serde_json::json!([])))
        .collect();
    body.insert("errors".into(), serde_json::json!([e]));
    serde_json::Value::Object(body).to_string()
}

/// `f` off the async workers; a panic in it comes back as its message. `f` keeps the caller's
/// `kept_only`, so a read it waits on with `block_on` does too.
pub async fn off<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let kept = in_kept_only();
    tokio::task::spawn_blocking(move || match kept {
        true => KEPT_ONLY.sync_scope((), f),
        false => f(),
    })
    .await
    .map_err(|e| e.to_string())
}

/// `read` in its own task, waited on at most `max`: a request is answered in about that even
/// when the read is cold, and the read goes on to fill its cache for the next one. `None` when the
/// request gave up; then `late` gets the read once it lands, so a page told to wait can be told
/// to read again. `Some(Err)` is a read that panicked. The read keeps the request's `kept_only`.
pub async fn within<T: Send + 'static>(
    max: Duration,
    read: impl Future<Output = T> + Send + 'static,
    late: impl FnOnce(&T) + Send + 'static,
) -> Option<Result<T, String>> {
    // Who settled first, the read or the request giving up: one CAS each, so a read that lands
    // just as the request gives up is either answered or called late, never neither.
    const READING: u8 = 0; // mechanism: a state tag, no setting
    const ANSWERED: u8 = 1; // mechanism: a state tag, no setting
    const GAVE_UP: u8 = 2; // mechanism: a state tag, no setting
    let settled = Arc::new(std::sync::atomic::AtomicU8::new(READING));
    let mine = settled.clone();
    let mut fill = tokio::spawn(carried(async move {
        let (v, before) = stamped(read).await;
        let swap = mine.compare_exchange(READING, ANSWERED, Ordering::SeqCst, Ordering::SeqCst);
        if swap.is_err() {
            late(&v);
        }
        (v, before)
    }));
    let joined = match tokio::time::timeout(max, &mut fill).await {
        Ok(j) => j,
        Err(_) => {
            let swap =
                settled.compare_exchange(READING, GAVE_UP, Ordering::SeqCst, Ordering::SeqCst);
            if swap.is_ok() {
                return None;
            }
            fill.await
        }
    };
    Some(joined.map_err(|e| e.to_string()).map(|(v, before)| {
        if before {
            read_before_write();
        }
        v
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_cold_read_answers_none_at_its_bound_and_calls_late_once_it_lands() {
        let late = Arc::new(AtomicU64::new(0));
        let l = late.clone();
        let slow = async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            7
        };
        let r = within(Duration::from_secs(2), slow, move |v| {
            l.store(*v, Ordering::SeqCst);
        })
        .await;
        assert!(r.is_none(), "past its bound the request gives up");
        assert_eq!(late.load(Ordering::SeqCst), 0, "not landed yet");
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(
            late.load(Ordering::SeqCst),
            7,
            "the read went on and landed late"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_inside_its_bound_is_answered_and_never_late() {
        let late = Arc::new(AtomicBool::new(false));
        let l = late.clone();
        let r = within(Duration::from_secs(2), async { 7 }, move |_| {
            l.store(true, Ordering::SeqCst);
        })
        .await;
        assert_eq!(r, Some(Ok(7)));
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(!late.load(Ordering::SeqCst), "an answered read is not late");
    }

    #[test]
    fn a_failed_read_still_gives_the_table_a_body() {
        let v: serde_json::Value =
            serde_json::from_str(&failed(&["rows", "runs"], "gone".into())).unwrap();
        assert_eq!(v["rows"], serde_json::json!([]));
        assert_eq!(v["runs"], serde_json::json!([]));
        assert_eq!(v["errors"][0], "gone");
    }
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Notify;

    /// A `resync` outdates every cache, whatever its kinds; any other kind only its own.
    #[test]
    fn a_resync_counts_as_a_write_to_every_ledger() {
        let (tx, mut rx) = broadcast::channel(4);
        tx.send(r#"{"kind":"asks"}"#.to_string()).unwrap();
        assert!(!written(&mut rx, &["queue"]));
        tx.send(r#"{"kind":"resync"}"#.to_string()).unwrap();
        assert!(written(&mut rx, &["queue"]));
    }

    fn counter() -> Arc<AtomicUsize> {
        Arc::new(AtomicUsize::new(0))
    }

    fn count(reads: &Arc<AtomicUsize>, n: u32) -> impl Future<Output = Result<u32, String>> {
        let reads = reads.clone();
        async move {
            reads.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err("down".into())
            } else {
                Ok(n)
            }
        }
    }

    /// Let every spawned refresh run to its end.
    async fn settle() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_read_past_its_max_age_is_waited_on_and_a_younger_one_answers() {
        const MAX: Duration = Duration::from_secs(100);
        let c: ReadCache<u32, 30> = ReadCache::new("test").never_older_than(MAX);
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        // Stale by its TTL and younger than the bound: answered at once, refreshed behind.
        tokio::time::advance(MAX - Duration::from_secs(1)).await;
        assert_eq!(*c.get((), count(&reads, 2)).await.unwrap(), 1);
        settle().await;
        // At the bound the kept read answers nothing, in `kept_only` too.
        tokio::time::advance(MAX).await;
        assert_eq!(*kept_only(c.get((), count(&reads, 3))).await.unwrap(), 3);
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        // A failed fresh read is the caller's error, not the old answer.
        tokio::time::advance(MAX).await;
        assert!(c.get((), count(&reads, 0)).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_started_before_a_waited_read_does_not_overwrite_it() {
        const MAX: Duration = Duration::from_secs(100);
        let c: ReadCache<u32, 30> = ReadCache::new("test").never_older_than(MAX);
        let reads = counter();
        c.get((), count(&reads, 1)).await.unwrap();
        tokio::time::advance(MAX - Duration::from_secs(1)).await;
        let gate = Arc::new(Notify::new());
        let held = gate.clone();
        let slow = async move {
            held.notified().await;
            Ok::<u32, String>(2)
        };
        assert_eq!(*c.get((), slow).await.unwrap(), 1);
        settle().await; // the refresh has started
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 3);
        gate.notify_one();
        settle().await;
        assert_eq!(*c.get((), count(&reads, 4)).await.unwrap(), 3);
    }

    #[tokio::test]
    async fn a_view_is_drawn_once_per_read_and_a_refreshed_read_draws_again() {
        let c: ViewCache<String, 60, Same<u32>> = ViewCache::new("test");
        let draws = counter();
        let draw = |n: &Arc<AtomicUsize>| {
            let n = n.clone();
            move || n.fetch_add(1, Ordering::SeqCst).to_string()
        };
        let read = Arc::new(7);
        let first = c.body(Same::of(&read), &["rows"], draw(&draws)).await;
        let again = c.body(Same::of(&read), &["rows"], draw(&draws)).await;
        assert_eq!((first.as_str(), again.as_str()), ("0", "0"));
        assert_eq!(draws.load(Ordering::SeqCst), 1, "the same read draws once");
        // negative control: a refreshed read, equal in value, is a new key.
        let fresh = Arc::new(7);
        assert_eq!(c.body(Same::of(&fresh), &["rows"], draw(&draws)).await, "1");
        // a draw that panicked is the table's failed body, never a hung request.
        let other = Arc::new(8);
        let body = c.body(Same::of(&other), &["rows"], || panic!("boom")).await;
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["rows"], serde_json::json!([]));
        assert!(v["errors"][0].as_str().is_some());
    }

    #[tokio::test]
    async fn a_first_read_waits_and_is_shared_per_key_and_a_failure_is_not_kept() {
        let c: ReadCache<u32, 60, &str> = ReadCache::new("test");
        let reads = counter();
        assert_eq!(*c.get("a", count(&reads, 1)).await.unwrap(), 1);
        assert_eq!(
            *c.get("a", count(&reads, 2)).await.unwrap(),
            1,
            "kept while fresh"
        );
        assert_eq!(
            *c.get("b", count(&reads, 3)).await.unwrap(),
            3,
            "another key reads"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(c.get("c", count(&reads, 0)).await.unwrap_err(), "down");
        assert_eq!(
            *c.get("c", count(&reads, 4)).await.unwrap(),
            4,
            "a failure is not kept"
        );
    }

    /// A write once dropped the kept read, so the next request waited on a full refresh (alerts:
    /// 15 s on razer) to show it. Now it answers at once and the refresh runs behind.
    #[tokio::test]
    async fn a_read_after_a_write_answers_the_kept_read_at_once_and_refreshes_behind() {
        let mut rx = announced();
        let c: ReadCache<u32, 60> = ReadCache::new("write-test");
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        c.clear();
        // The refresh blocks until released, so an answer that waited on it would hang here.
        let gate = Arc::new(Notify::new());
        let g = gate.clone();
        let r = reads.clone();
        let slow = async move {
            r.fetch_add(1, Ordering::SeqCst);
            g.notified().await;
            Ok::<_, String>(2)
        };
        assert_eq!(*c.get((), slow).await.unwrap(), 1, "the kept read, at once");
        settle().await;
        assert_eq!(reads.load(Ordering::SeqCst), 2, "and a refresh started");
        gate.notify_waiters();
        landed(&mut rx, "write-test").await;
        assert_eq!(
            *c.get((), count(&reads, 9)).await.unwrap(),
            2,
            "the write shows"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 2, "and is fresh");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stale_read_is_answered_at_once_and_refreshed_once_behind() {
        let c: Arc<ReadCache<u32, 60>> = Arc::new(ReadCache::new("test"));
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        tokio::time::advance(Duration::from_secs(61)).await;
        // The refresh blocks until released, so an answer that waited on it would hang here.
        let gate = Arc::new(Notify::new());
        let slow = |n: u32| {
            let (gate, reads) = (gate.clone(), reads.clone());
            async move {
                reads.fetch_add(1, Ordering::SeqCst);
                gate.notified().await;
                Ok::<_, String>(n)
            }
        };
        assert_eq!(*c.get((), slow(2)).await.unwrap(), 1, "stale, at once");
        assert_eq!(*c.get((), slow(3)).await.unwrap(), 1, "still stale");
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            2,
            "one refresh, not one per request"
        );
        gate.notify_waiters();
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 9)).await.unwrap(),
            2,
            "the refresh landed"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 2, "and is fresh");
    }

    #[tokio::test]
    async fn an_outdate_refreshes_behind_and_a_clear_during_it_refreshes_again() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        c.outdate();
        assert_eq!(
            *c.get((), count(&reads, 2)).await.unwrap(),
            1,
            "stale, at once"
        );
        settle().await;
        assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 2, "refreshed");

        // A refresh that started before a write lands stale, so the next read refreshes again.
        let gate = Arc::new(Notify::new());
        let g = gate.clone();
        c.outdate();
        let before = async move {
            g.notified().await;
            Ok::<_, String>(40)
        };
        assert_eq!(*c.get((), before).await.unwrap(), 2);
        c.clear();
        assert_eq!(
            *c.get((), count(&reads, 5)).await.unwrap(),
            2,
            "the write: at once"
        );
        settle().await;
        gate.notify_waiters();
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 6)).await.unwrap(),
            40,
            "the read from before it, stale"
        );
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 7)).await.unwrap(),
            6,
            "refreshed after the write"
        );
    }

    #[tokio::test]
    async fn a_kept_answer_is_stamped_only_once_a_write_outdates_it() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        let (v, before) = stamped(c.get((), count(&reads, 1))).await;
        assert_eq!((*v.unwrap(), before), (1, false), "a first read");
        let (v, before) = stamped(c.get((), count(&reads, 2))).await;
        assert_eq!((*v.unwrap(), before), (1, false), "kept, no write since");
        c.outdate();
        let (v, before) = stamped(c.get((), count(&reads, 2))).await;
        assert_eq!((*v.unwrap(), before), (1, false), "an event is no write");
        c.clear();
        let (v, before) = stamped(c.get((), count(&reads, 2))).await;
        assert_eq!((*v.unwrap(), before), (1, true), "kept from before a write");
        assert!(
            !stamped(async {}).await.1,
            "a request no cache answered is not stamped"
        );
    }

    #[tokio::test]
    async fn a_refresh_from_before_a_write_is_stamped_until_one_after_it_lands() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        c.get((), count(&reads, 1)).await.unwrap();
        let gate = Arc::new(Notify::new());
        let g = gate.clone();
        c.outdate();
        let slow = async move {
            g.notified().await;
            Ok::<_, String>(40)
        };
        assert_eq!(*c.get((), slow).await.unwrap(), 1);
        c.clear();
        let (v, before) = stamped(c.get((), count(&reads, 5))).await;
        assert_eq!(
            (*v.unwrap(), before),
            (1, true),
            "the copy from before the write"
        );
        settle().await;
        gate.notify_waiters();
        settle().await;
        let (v, before) = stamped(c.get((), count(&reads, 6))).await;
        assert_eq!(
            (*v.unwrap(), before),
            (40, true),
            "a refresh from before the write"
        );
        settle().await;
        let (v, before) = stamped(c.get((), count(&reads, 7))).await;
        assert_eq!((*v.unwrap(), before), (6, false), "read after the write");
    }

    #[tokio::test]
    async fn a_read_in_its_own_task_stamps_the_request() {
        let c: Arc<ReadCache<u32, 60>> = Arc::new(ReadCache::new("test"));
        let reads = counter();
        c.get((), count(&reads, 6)).await.unwrap();
        c.clear();
        let c2 = c.clone();
        let r = count(&reads, 8);
        let (v, before) = stamped(within(
            Duration::from_secs(5),
            async move { c2.get((), r).await },
            |_| {},
        ))
        .await;
        assert_eq!(
            (*v.unwrap().unwrap().unwrap(), before),
            (6, true),
            "a read in its own task (`within`) stamps the request"
        );
        assert!(
            include_str!("../static/ui.js").contains(&format!("\"{BEFORE_WRITE}\")")),
            "the page reads the stamp by this name"
        );
    }

    #[tokio::test]
    async fn a_read_in_its_own_task_keeps_the_requests_kept_only() {
        let c: Arc<ReadCache<u32, 60>> = Arc::new(ReadCache::new("test"));
        let reads = counter();
        c.get((), count(&reads, 6)).await.unwrap();
        let ask = |n| {
            let (c, r) = (c.clone(), count(&reads, n));
            c.outdate();
            within(
                Duration::from_secs(5),
                async move { c.get((), r).await },
                |_| {},
            )
        };
        let v = kept_only(ask(7)).await;
        assert_eq!(*v.unwrap().unwrap().unwrap(), 6, "answered as kept");
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "a read in its own task (`within`) keeps the request's kept_only"
        );
        let (oc, or) = (c.clone(), count(&reads, 9));
        oc.outdate();
        let rt = tokio::runtime::Handle::current();
        kept_only(off(move || rt.block_on(oc.get((), or))))
            .await
            .unwrap()
            .unwrap();
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "a read waited on from `off` keeps it too"
        );
        ask(8).await;
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            2,
            "a page's request refreshes it"
        );
    }

    #[tokio::test]
    async fn a_first_read_a_write_cleared_in_flight_is_stale() {
        let c: Arc<ReadCache<u32, 60>> = Arc::new(ReadCache::new("test"));
        let reads = counter();
        let gate = Arc::new(Notify::new());
        let g = gate.clone();
        let first = tokio::spawn({
            let c = c.clone();
            async move {
                c.get((), async move {
                    g.notified().await;
                    Ok::<_, String>(1)
                })
                .await
            }
        });
        settle().await;
        // The read holds the lock; a clear that waited on it would hang here.
        c.clear();
        gate.notify_waiters();
        assert_eq!(
            *first.await.unwrap().unwrap(),
            1,
            "its caller still gets it"
        );
        assert_eq!(
            *c.get((), count(&reads, 2)).await.unwrap(),
            1,
            "the next read answers at once"
        );
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 3)).await.unwrap(),
            2,
            "and read one after the write behind it"
        );
    }

    #[tokio::test]
    async fn a_refresh_that_panics_does_not_stop_the_next_one() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        c.outdate();
        let boom = async { panic!("read failed") as Result<u32, String> };
        assert_eq!(*c.get((), boom).await.unwrap(), 1);
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 2)).await.unwrap(),
            1,
            "stale, at once"
        );
        settle().await;
        assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 2, "refreshed");
    }
    #[tokio::test]
    async fn a_refresh_that_fails_keeps_the_stale_answer() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        c.outdate();
        assert_eq!(*c.get((), count(&reads, 0)).await.unwrap(), 1);
        settle().await;
        assert_eq!(
            *c.get((), count(&reads, 2)).await.unwrap(),
            1,
            "kept, tried again"
        );
        settle().await;
        assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn an_unsettled_answer_is_shown_and_read_again() {
        let c: ReadCache<u32, 60> = ReadCache::new("test");
        let reads = counter();
        assert_eq!(*c.get_if((), count(&reads, 6), |_| false).await.unwrap(), 6);
        assert_eq!(*c.get((), count(&reads, 7)).await.unwrap(), 6);
        settle().await;
        assert_eq!(*c.get((), count(&reads, 8)).await.unwrap(), 7);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    /// Whether a `slot` wait got a slot, and the clear count it returned, from a task of its own.
    fn wait_for_slot(
        c: &ReadCache<u32, 60>,
        slots: &'static Semaphore,
    ) -> tokio::task::JoinHandle<(bool, u64)> {
        let i = c.inner();
        tokio::spawn(async move {
            let (permit, cleared) = slot(&i, Some(slots), 0).await;
            (permit.is_some(), cleared)
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_waits_for_a_slot_and_a_stuck_one_gives_it_back() {
        static SLOT: Semaphore = Semaphore::const_new(1);
        let c: ReadCache<u32, 60> = ReadCache::new("slot-test");
        let (permit, _) = slot(&c.inner(), Some(&SLOT), 0).await;
        let (done, finish) = tokio::sync::oneshot::channel::<()>();
        let stuck = tokio::spawn(held(permit, async move {
            let _ = finish.await;
            1
        }));
        let waiting = wait_for_slot(&c, &SLOT);
        settle().await;
        assert!(
            !waiting.is_finished(),
            "the one slot is held, so the second waits"
        );
        // The first is stuck: past SLOT_HOLD it gives the slot back and runs on without it.
        tokio::time::advance(SLOT_HOLD).await;
        assert_eq!(waiting.await.unwrap(), (true, 0));
        done.send(()).unwrap();
        assert_eq!(stuck.await.unwrap(), 1);
        assert_eq!(SLOT.available_permits(), 1, "every slot is given back");
    }

    #[tokio::test]
    async fn a_landed_refresh_frees_its_slot_for_the_next() {
        static SLOT: Semaphore = Semaphore::const_new(1);
        let c: ReadCache<u32, 60> = ReadCache::new("slot-landed-test");
        let (permit, _) = slot(&c.inner(), Some(&SLOT), 0).await;
        let (done, finish) = tokio::sync::oneshot::channel::<()>();
        let first = tokio::spawn(held(permit, async move {
            let _ = finish.await;
        }));
        let waiting = wait_for_slot(&c, &SLOT);
        settle().await;
        assert!(
            !waiting.is_finished(),
            "the slot is held, so the second waits"
        );
        done.send(()).unwrap();
        first.await.unwrap();
        assert_eq!(waiting.await.unwrap(), (true, 0));
    }

    #[tokio::test]
    async fn a_write_reads_at_once_past_a_refresh_waiting_for_a_slot() {
        static SLOT: Semaphore = Semaphore::const_new(1);
        let c: ReadCache<u32, 60> = ReadCache::new("slot-write-test");
        let busy = SLOT.acquire().await.unwrap();
        let waiting = wait_for_slot(&c, &SLOT);
        settle().await;
        assert!(
            !waiting.is_finished(),
            "every slot is busy, so the refresh waits"
        );
        c.clear();
        assert_eq!(
            waiting.await.unwrap(),
            (false, 1),
            "a write wakes it to read at once, in no slot, at the write's clear count"
        );
        drop(busy);
        // Negative control: with no slots (none set, or a refresh after a write) it returns at once.
        let (permit, cleared) = slot(&c.inner(), None, 1).await;
        assert!(permit.is_none());
        assert_eq!(cleared, 1);
    }

    /// The announcements, from one channel every test shares (the sink is set once).
    pub(crate) fn announced() -> broadcast::Receiver<String> {
        static TX: OnceLock<broadcast::Sender<String>> = OnceLock::new();
        let tx = TX.get_or_init(|| {
            let (tx, _) = broadcast::channel(64);
            announce_to(tx.clone());
            tx
        });
        tx.subscribe()
    }

    /// Wait for `name`'s next `ready`, skipping other tests' announcements.
    pub(crate) async fn landed(rx: &mut broadcast::Receiver<String>, name: &str) {
        while !is_ready(&rx.recv().await.unwrap(), name) {}
    }

    #[test]
    fn is_ready_matches_only_its_own_landed_refresh() {
        assert!(is_ready(r#"{"kind":"ready","of":"builds"}"#, "builds"));
        assert!(!is_ready(r#"{"kind":"ready","of":"suites"}"#, "builds"));
        assert!(!is_ready(r#"{"kind":"builds"}"#, "builds"));
        assert!(!is_ready("not json", "builds"));
    }

    #[tokio::test]
    async fn a_landed_refresh_is_announced_by_name() {
        let mut rx = announced();
        let c: ReadCache<u32, 60> = ReadCache::new("announce-test");
        let reads = counter();
        c.get((), count(&reads, 1)).await.unwrap();
        c.outdate();
        c.get((), count(&reads, 2)).await.unwrap();
        landed(&mut rx, "announce-test").await;
        assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn an_event_cache_goes_stale_on_its_kind_and_not_otherwise() {
        let mut rx = announced();
        let (tx, _) = broadcast::channel(8);
        // No floor, so this is about which kinds outdate it (the floor's tests are below).
        let c: EventCache<u32, 60> =
            EventCache::new(tx.subscribe(), &["queue"], "event-test").at_most_every(Duration::ZERO);
        assert_eq!(*c.get((), || 1).await.unwrap(), 1);
        tx.send(r#"{"kind":"transcript"}"#.into()).unwrap();
        tx.send(r#"{"kind":"ready","of":"queue"}"#.into()).unwrap();
        assert_eq!(
            *c.get((), || 2).await.unwrap(),
            1,
            "another kind, or a landing, keeps it"
        );
        tx.send(r#"{"kind":"queue"}"#.into()).unwrap();
        assert_eq!(
            *c.get((), || 3).await.unwrap(),
            1,
            "its kind: stale, at once"
        );
        landed(&mut rx, "event-test").await;
        assert_eq!(*c.get((), || 4).await.unwrap(), 3, "refreshed behind");
        c.clear();
        assert_eq!(
            *c.get((), || 5).await.unwrap(),
            3,
            "a write: the kept read, at once"
        );
        landed(&mut rx, "event-test").await;
        assert_eq!(*c.get((), || 6).await.unwrap(), 5, "refreshed behind");
    }

    #[test]
    fn an_event_inside_the_floor_keeps_the_read_and_one_past_it_does_not() {
        let (s, ttl, floor) = (
            Duration::from_secs,
            Duration::from_secs(120),
            Duration::from_secs(60),
        );
        assert!(
            is_fresh(true, false, s(59), ttl, floor),
            "an event inside the floor"
        );
        assert!(
            !is_fresh(true, false, s(60), ttl, floor),
            "the same event past it"
        );
        assert!(
            !is_fresh(true, false, s(0), ttl, Duration::ZERO),
            "no floor: stale at once"
        );
        assert!(
            is_fresh(true, true, s(119), ttl, floor),
            "no event: the TTL alone"
        );
        assert!(
            !is_fresh(true, true, s(120), ttl, floor),
            "past the TTL whatever the floor"
        );
        assert!(
            !is_fresh(false, true, s(1), ttl, floor),
            "an unsettled read is read again"
        );
    }

    #[tokio::test]
    async fn an_event_cache_with_a_floor_answers_the_kept_read_through_an_event_and_a_clear_refreshes_now(
    ) {
        let mut rx = announced();
        let (tx, _) = broadcast::channel(8);
        let c: EventCache<u32, 60> = EventCache::new(tx.subscribe(), &["queue"], "floor-test")
            .at_most_every(Duration::from_secs(3600));
        assert_eq!(*c.get((), || 1).await.unwrap(), 1);
        tx.send(r#"{"kind":"queue"}"#.into()).unwrap();
        assert_eq!(*c.get((), || 2).await.unwrap(), 1);
        settle().await;
        assert_eq!(
            *c.get((), || 3).await.unwrap(),
            1,
            "no refresh ran behind it"
        );
        c.clear();
        assert_eq!(
            *c.get((), || 4).await.unwrap(),
            1,
            "a clear: the kept read at once"
        );
        // The refresh the event deferred to the floor's end runs now, with that request's read.
        landed(&mut rx, "floor-test").await;
        assert_eq!(
            *c.get((), || 5).await.unwrap(),
            2,
            "refreshed behind, not held to the floor"
        );
    }

    /// Every event cache has a floor, not only the ones a module tuned: with none, the home and
    /// queue reads ran once per queue write for as long as a page was open (1,623 and 1,457 runs a
    /// day on razer). An event inside it waits for the floor's end; a write does not wait.
    #[tokio::test(start_paused = true)]
    async fn an_event_cache_has_a_floor_by_default_and_a_write_inside_it_reads_at_once() {
        let mut rx = announced();
        let (tx, _) = broadcast::channel(8);
        let c: EventCache<u32, 60> = EventCache::new(tx.subscribe(), &["queue"], "default-floor");
        let reads = counter();
        let read = |n: u32| {
            let reads = reads.clone();
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                n
            }
        };
        assert_eq!(*c.get((), read(1)).await.unwrap(), 1);
        tx.send(r#"{"kind":"queue"}"#.into()).unwrap();
        assert_eq!(*c.get((), read(2)).await.unwrap(), 1, "the kept read");
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "the event waits for the floor"
        );
        tokio::time::advance(EVENT_FLOOR).await;
        landed(&mut rx, "default-floor").await;
        assert_eq!(*c.get((), read(3)).await.unwrap(), 2, "read once it ended");

        tx.send(r#"{"kind":"queue"}"#.into()).unwrap();
        assert_eq!(*c.get((), read(4)).await.unwrap(), 2, "a new floor: kept");
        settle().await;
        assert_eq!(reads.load(Ordering::SeqCst), 2, "waiting again");
        c.clear();
        landed(&mut rx, "default-floor").await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            3,
            "a write inside it read at once"
        );
        assert_eq!(*c.get((), read(5)).await.unwrap(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn an_event_inside_the_floor_is_refreshed_once_the_floor_ends_and_announced() {
        let mut rx = announced();
        let c: ReadCache<u32, 120> =
            ReadCache::new("floor-defer-test").at_most_every(Duration::from_secs(60));
        let reads = counter();
        assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
        tokio::time::advance(Duration::from_secs(10)).await;
        c.outdate();
        assert_eq!(
            *c.get((), count(&reads, 2)).await.unwrap(),
            1,
            "inside the floor: the kept read"
        );
        assert_eq!(
            *c.get((), count(&reads, 3)).await.unwrap(),
            1,
            "one deferred refresh, not one per request"
        );
        settle().await;
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "nothing read before the floor ends"
        );
        tokio::time::advance(Duration::from_secs(50)).await;
        landed(&mut rx, "floor-defer-test").await;
        assert_eq!(reads.load(Ordering::SeqCst), 2, "read once the floor ended");
        assert_eq!(
            *c.get((), count(&reads, 9)).await.unwrap(),
            2,
            "the deferred refresh landed and is fresh"
        );
    }

    #[tokio::test]
    async fn a_panic_off_the_workers_is_an_err() {
        let r = off(|| -> u32 { panic!("boom") }).await;
        assert!(r.unwrap_err().contains("panic"));
    }
}
