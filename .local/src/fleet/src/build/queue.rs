//! The host's build queue. build.lock is held by each admission for an instant, and runs/ beside it has one ticket per
//! build that waits or runs, flock-held by its build until that exits, so a ticket no one can be found holding is a
//! dead build's and is swept. A build starts when the slice's room, less the part of each running build's promise its
//! scope does not hold yet, fits its need and the running builds leave it a build job ([`decide`]); its promise is the
//! scope's MemoryMax. Why not one build at a time: razer-laptop, 2026-12-29 23:27, 19 builds waited on the one slot
//! with 18 GB available and load 8 on 16 cores, a 22s overlay gate build among them for 25 min (ar-12259). Why
//! promises: ctl-hel1, 2026-12-18 13:44, two fleet-node installs and an autopull pass built at once, three rustc at 2.2,
//! 1.8 and 1.6 GB in the 6 GB user@1000 slice, and the kernel killed at the slice, not in a scope (ar-10550).
//!
//! A ticket is one line: `wait <need> <since> <next 0|1>` while it waits, `run <need> <since> <promise MiB> <jobs>
//! <unit> <deploy 0|1>` once admitted. A shell that holds its turn across several commands (dotfiles-autopull) opens
//! the ticket on its own descriptor and `agent-core build turn` locks that one, since a flock is the open file's: the
//! lock stays the shell's after this process exits, until the shell closes it.
//!
//! The deploy's claim on its turn, build.first: a dotfiles-autopull pass holds it shared from its first staged build to
//! its last ([`claim`]), and while it runs no build, every other build that would start leaves it its need and a build
//! job, so the deploy is never held back by builds that started after it asked. Without it each landing's overlay
//! builds went ahead of the deploy: razer-laptop, 2026-12-23 21:53 and 22:08, two passes spent their 900s budget
//! waiting behind four landings and left main undeployed (ar-11632). The after round holds no claim: no fast-forward
//! waits on it, and its hour-long builds would hold every landing off.

use super::{Host, NEED_MB, NO_JOB, NO_ROOM, ROOM_SECS};
use agent_core::files::{flock_polled, Mode};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The turns this process has taken, which names each one's ticket.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// How long a waiting build may be passed by younger builds that fit before each of them leaves it its need and a job,
/// so a stream of light builds never starves a heavy one.
const TURN_SECS: i64 = 600; // mechanism: past a release build of one crate, so a pass is rare and its wait is bounded

/// How long the deploy's claim waits for a build that looks at it, which holds it exclusive only for an instant.
const CLAIM_SECS: u64 = 10; // mechanism: a guard on a stuck holder, against exclusive holds of an instant

/// What a build asks its turn for.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// The room it waits for, in MiB.
    pub need: u64,
    /// Ahead of other builds: an after build, the one a running unit (the hub, agent-web) waits on.
    pub next: bool,
    /// The deploy's own build: its shell holds the claim.
    pub first: bool,
    /// The longest it waits, in seconds; None: as long as builds hold the jobs, and [`ROOM_SECS`] from the first
    /// reading with no room.
    pub wait: Option<i64>,
}

/// Where a turn's ticket comes from.
pub enum Ticket {
    /// One this process makes and holds, gone when its [`Turn`] drops.
    Own,
    /// The shell's descriptor on the dot path it opened in runs/; the shell lets it go.
    Fd(i32, PathBuf),
}

/// A build's turn: its ticket, and the jobs and memory it was given.
#[derive(Debug)]
pub struct Turn {
    pub ticket: PathBuf,
    /// The scope unit named after the ticket.
    pub unit: Option<String>,
    pub jobs: u64,
    /// Its promise, the scope's MemoryMax in MiB; None where nothing gives a number.
    pub mem: Option<u64>,
    held: Option<File>,
}

impl Turn {
    /// The turn a ticket admitted, read back from its run line; None for one that is not admitted.
    pub fn read(ticket: &Path) -> Option<Turn> {
        let text = fs::read_to_string(ticket).ok()?;
        let f: Vec<&str> = text.lines().next()?.split_whitespace().collect();
        if f.first() != Some(&"run") || f.len() < 6 {
            return None;
        }
        let promise = num(&f, 3).max(0) as u64;
        Some(Turn {
            ticket: ticket.to_path_buf(),
            unit: Some(f[5].to_string()).filter(|u| u != "-"),
            jobs: num(&f, 4).max(1) as u64,
            mem: Some(promise).filter(|&m| m > 0),
            held: None,
        })
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.held.take().is_some() {
            let _ = fs::remove_file(&self.ticket);
        }
    }
}

/// Wait for this build's turn. Says through `say` why it waits, again when that changes between memory and jobs,
/// then waits as [`Ask::wait`] says; Err([`NO_JOB`]) when the jobs never came, Err([`NO_ROOM`]) when the room did not,
/// Err(1) when the queue cannot be read, and the ticket is gone.
pub fn take(
    host: &Host,
    ask: &Ask,
    ticket: Ticket,
    say: &mut dyn FnMut(&str),
) -> Result<Turn, i32> {
    let runs = host.dir.join("runs");
    fs::create_dir_all(&runs).map_err(|_| 1)?;
    let since = now();
    let (path, held) = open_ticket(&runs, ticket, ask, since)?;
    let unit = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut w = Waits {
        said: None,
        short: String::new(),
        secs: ask.wait,
        start: Instant::now(),
    };
    loop {
        let free = host.free_mb();
        let r = match admission_lock(host) {
            Ok(Some(_lock)) => admit(host, ask, &path, since, free),
            // A lock held past the guard is a busy admission, not a failure: the build waits one more poll.
            Ok(None) => Err(w.busy()),
            Err(_) => Err((1, String::new())),
        };
        let (rc, why) = match r {
            Ok((jobs, mem)) => {
                return Ok(Turn {
                    ticket: path,
                    unit,
                    jobs,
                    mem,
                    held,
                })
            }
            Err(e) => e,
        };
        match w.refused(rc, why, host.poll, say) {
            Some(pause) => std::thread::sleep(pause),
            None => {
                let _ = fs::remove_file(&path);
                return Err(rc);
            }
        }
    }
}

/// The ticket in runs/, its wait line written: one of this process's own, locked and held here, or the shell's on fd N.
fn open_ticket(
    runs: &Path,
    ticket: Ticket,
    ask: &Ask,
    since: i64,
) -> Result<(PathBuf, Option<File>), i32> {
    match ticket {
        Ticket::Own => {
            // unique in this process too, whose threads (close-diff's, a test's) may each take a turn
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dot = runs.join(format!(".build-{}-{n}", std::process::id()));
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&dot)
                .map_err(|_| 1)?;
            f.try_lock().map_err(|_| 1)?;
            Ok((enter(&mut f, &dot, ask, since).map_err(|_| 1)?, Some(f)))
        }
        Ticket::Fd(fd, dot) => {
            // SAFETY: the shell opened fd N on <dot> for this call (checked below) and keeps its own copy; the lock
            // is the open file's, so it stays the shell's when this process closes its copy.
            let mut f = unsafe { File::from_raw_fd(fd) };
            let same = match (f.metadata(), fs::metadata(&dot)) {
                (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                _ => false,
            };
            if !same || f.try_lock().is_err() {
                std::mem::forget(f);
                return Err(1);
            }
            Ok((enter(&mut f, &dot, ask, since).map_err(|_| 1)?, None))
        }
    }
}

/// A turn's waiting so far: the exit it last said it waits on, why, and its limit from `start` (None: no limit yet).
struct Waits {
    said: Option<i32>,
    short: String,
    secs: Option<i64>,
    start: Instant,
}

impl Waits {
    /// A busy build.lock, read as the last refusal.
    fn busy(&self) -> (i32, String) {
        let why = if self.short.is_empty() {
            "other builds were being admitted".into()
        } else {
            self.short.clone()
        };
        (self.said.unwrap_or(NO_JOB), why)
    }

    /// Count a refusal: say why when the reason changed, start the room limit at the first NO_ROOM, and give the
    /// pause before the next try, never past the limit; None when the turn gives up.
    fn refused(
        &mut self,
        rc: i32,
        why: String,
        poll: Duration,
        say: &mut dyn FnMut(&str),
    ) -> Option<Duration> {
        self.short = why;
        if self.said != Some(rc) && rc != 1 {
            let what = if rc == NO_ROOM {
                "waiting for memory"
            } else {
                "waiting for a build job"
            };
            say(&format!("{what}: {}", self.short));
            self.said = Some(rc);
        }
        if rc == NO_ROOM && self.secs.is_none() {
            self.secs = Some(ROOM_SECS);
            self.start = Instant::now();
        }
        let left = self
            .secs
            .map(|s| Duration::from_secs(s.max(0) as u64).saturating_sub(self.start.elapsed()));
        if rc == 1 || left.is_some_and(|l| l.is_zero()) {
            return None;
        }
        // the one wait: no event says a build ended or a cgroup's memory fell (Host::poll)
        Some(left.map_or(poll, |l| l.min(poll)))
    }
}

/// Take the deploy's claim on the shell's descriptor `fd` (opened on build.first), shared, within [`CLAIM_SECS`]; the
/// claim stays the shell's until it closes that descriptor. False when it was not taken.
pub fn claim(fd: i32) -> bool {
    // SAFETY: the shell opened fd N on build.first for this call and keeps its own copy, which keeps the lock.
    let f = unsafe { File::from_raw_fd(fd) };
    matches!(flock_polled(f, Mode::Shared, CLAIM_SECS), Ok(Some(_)))
}

/// Write the wait line through the locked ticket, then rename it in from its dot name, which the sweep skips, so no
/// sweep sees it unlocked.
fn enter(f: &mut File, dot: &Path, ask: &Ask, since: i64) -> std::io::Result<PathBuf> {
    f.set_len(0)?;
    f.seek(SeekFrom::Start(0))?;
    writeln!(f, "wait {} {since} {}", ask.need, u8::from(ask.next))?;
    let name = dot
        .file_name()
        .map(|n| n.to_string_lossy().trim_start_matches('.').to_string())
        .unwrap_or_default();
    let to = dot.with_file_name(name);
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a locked ticket into the queue: a copy would drop its lock"
    )]
    fs::rename(dot, &to)?;
    Ok(to)
}

/// build.lock, exclusive within [`Host::lock_secs`]; None past it.
fn admission_lock(host: &Host) -> std::io::Result<Option<File>> {
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(host.dir.join("build.lock"))?;
    flock_polled(f, Mode::Exclusive, host.lock_secs)
}

/// What the other tickets hold.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Seen {
    /// What running builds were promised and their scopes do not hold yet, in MiB.
    pub owed: u64,
    pub used: u64,
    pub runs: u64,
    /// A running build is the deploy's.
    pub deploy: bool,
    /// The need of the waiting next build this one leaves room for.
    pub hub: Option<u64>,
    /// The oldest build waiting past TURN_SECS this one leaves room for: since, need.
    pub old: Option<(i64, u64)>,
}

/// With build.lock held, start this build if it fits beside the running ones, and mark its ticket running with its
/// promise ([`Host::mem_mb`]). Room is `free` ([`Host::free_mb`], read before the lock) less what running builds were
/// promised and their scopes do not hold yet; with no limit on the slice it is MemAvailable once a build runs, so a
/// workstation never stacks builds of half its RAM each, and the first build never waits.
fn admit(
    host: &Host,
    ask: &Ask,
    mine: &Path,
    since: i64,
    free: Option<u64>,
) -> Result<(u64, Option<u64>), (i32, String)> {
    let now = now();
    let mut seen = Seen::default();
    let mut tickets: Vec<PathBuf> = fs::read_dir(mine.parent().unwrap_or(Path::new(".")))
        .map_err(|_| (1, String::new()))?
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_file() && p != mine)
        .collect();
    tickets.sort();
    for t in tickets {
        let Ok(f) = File::open(&t) else { continue };
        if f.try_lock().is_ok() {
            let _ = fs::remove_file(&t);
            continue;
        }
        let text = fs::read_to_string(&t).unwrap_or_default();
        let Some(line) = text.lines().next() else {
            continue;
        };
        scan(&mut seen, line, |u| host.unit_mb(u), ask, since, now);
    }
    let free = free.or_else(|| {
        if seen.runs > 0 {
            host.available_mb()
        } else {
            None
        }
    });
    let other_claim = !ask.first && !seen.deploy && claim_held(host);
    let (jobs, room) = decide(host.ncpus(), &seen, free, other_claim, ask, now)?;
    let promise = host.mem_mb(Some(ask.need), room);
    let unit = mine
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let line = format!(
        "run {} {since} {} {jobs} {unit} {}\n",
        ask.need,
        promise.unwrap_or(0),
        u8::from(ask.first)
    );
    // in place: a new file in its stead would not be the one its build holds locked
    OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(mine)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|_| (1, String::new()))?;
    Ok((jobs, promise))
}

/// Count one other ticket's line into `seen`: a running build's promise its scope (`unit_mb`) does not hold yet, its
/// jobs and its deploy mark; a waiting next build's need, unless this one is a next build that asked before it; and
/// the oldest build waiting past TURN_SECS, which a next build does not leave room for: it goes after the deploy alone.
pub(super) fn scan(
    seen: &mut Seen,
    line: &str,
    unit_mb: impl Fn(&str) -> u64,
    ask: &Ask,
    since: i64,
    now: i64,
) {
    let f: Vec<&str> = line.split_whitespace().collect();
    match f.first() {
        Some(&"run") => {
            let promise = num(&f, 3).max(0) as u64;
            seen.owed += promise.saturating_sub(unit_mb(f.get(5).copied().unwrap_or_default()));
            seen.used += num(&f, 4).max(0) as u64;
            seen.runs += 1;
            seen.deploy |= f.get(6) == Some(&"1");
        }
        Some(&"wait") => {
            let (need, t0, next) = (num(&f, 1).max(0) as u64, num(&f, 2), f.get(3) == Some(&"1"));
            if next && !(ask.next && t0 >= since) && seen.hub.unwrap_or(0) < need {
                seen.hub = Some(need);
            }
            // A next waiter is kept as the hub's above, never a second time as the oldest.
            if !ask.next
                && !next
                && t0 < since
                && now - t0 >= TURN_SECS
                && seen.old.is_none_or(|(o, _)| t0 < o)
            {
                seen.old = Some((t0, need));
            }
        }
        _ => {}
    }
}

/// The jobs and the most this build may be promised, or the exit and why it waits. Jobs: the build CPUs (`n`) are
/// the most all builds run; the deploy's build gets half of them, any other build half of what is left, at most half,
/// light or not. Left for others by a build that is not the deploy's: the deploy's need and a job while another shell
/// holds its claim and runs no build (`other_claim`); a waiting next build's need and a job; and the oldest long
/// waiter's need and a job. Why next: razer-laptop's hub waited over 35 minutes behind a dozen builds, and every bar
/// read ? (2026-12-29 23:24, ar-12119). Why its need too: kept only a job, the after build there waited from 09:23 to
/// past 09:42 among 18 session builds on a slice with 5.7 GB of room (2026-12-30, ar-12390). A build of NEED_MB or more
/// may be promised its need for each job, any other NEED_MB for each. No limit on the slice: room is never short.
pub(super) fn decide(
    n: u64,
    seen: &Seen,
    free: Option<u64>,
    other_claim: bool,
    ask: &Ask,
    now: i64,
) -> Result<(u64, Option<u64>), (i32, String)> {
    let half = (n / 2).max(1) as i64;
    let (kept, kjobs, why) = kept_for_others(seen, other_claim, ask, now);
    let left = n as i64 - seen.used as i64 - kjobs;
    let mut jobs = if ask.first {
        half
    } else {
        (left / 2).min(half).max(1)
    };
    jobs = jobs.min(left);
    if jobs < 1 {
        return Err((
            NO_JOB,
            format!(
                "{} running builds hold the host's {n} build jobs{why}",
                seen.runs
            ),
        ));
    }
    let jobs = jobs as u64;
    let Some(free) = free else {
        return Ok((jobs, None));
    };
    let room = (free as i64 - seen.owed as i64 - kept as i64).max(0) as u64;
    if room < ask.need {
        let mut m = format!(
            "a build needs {} MiB and the user slice has {room} MiB of room",
            ask.need
        );
        if seen.owed > 0 {
            m.push_str(&format!(
                " beside {} MiB promised to {} running builds",
                seen.owed, seen.runs
            ));
        }
        m.push_str(&why);
        return Err((NO_ROOM, m));
    }
    Ok((jobs, Some((jobs * ask.need.max(NEED_MB)).min(room))))
}

/// What a build that is not the deploy's leaves for others, as [`decide`] says: MiB, jobs and the why's tail.
fn kept_for_others(seen: &Seen, other_claim: bool, ask: &Ask, now: i64) -> (u64, i64, String) {
    let (mut kept, mut kjobs, mut why) = (0u64, 0i64, String::new());
    if ask.first {
        return (kept, kjobs, why);
    }
    if other_claim {
        kept = NEED_MB;
        kjobs = 1;
        why.push_str(", the deploy's build goes first");
    }
    if let Some(h) = seen.hub {
        kept += h;
        kjobs += 1;
        why.push_str(", the hub's build goes first");
    }
    if let Some((t0, need)) = seen.old {
        kept += need;
        kjobs += 1;
        why.push_str(&format!(", a build waiting {}s goes first", now - t0));
    }
    (kept, kjobs, why)
}

/// Another shell holds the deploy's claim now. A claim that cannot be read is none.
fn claim_held(host: &Host) -> bool {
    File::open(host.dir.join("build.first"))
        .is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)))
}

/// Field `i` of a ticket line as a number, 0 when it is not one.
fn num(f: &[&str], i: usize) -> i64 {
    f.get(i).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn now() -> i64 {
    agent_core::now_secs() as i64
}
